use std::{
    collections::VecDeque,
    fs::{self, OpenOptions},
    io::Write,
    path::PathBuf,
    sync::atomic::{AtomicBool, Ordering},
    sync::{mpsc, Arc, Mutex},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

#[cfg(test)]
use crate::record::StubRecordProvider;
use crate::record::{EngineRecordProvider, RecordProvider};
use attend_store::Store;
use axum::{
    extract::{
        ws::{Message, WebSocket, WebSocketUpgrade},
        State,
    },
    http::{HeaderMap, StatusCode, Uri},
    response::{Html, IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::sync::broadcast;
use zoom_bridge::status::{self, MeetingInstance};
use zoom_bridge::{Event, Participant, Session};

use crate::config::Config;
use crate::connection::{classify_start_error, ZoomLink, ZoomState, ZoomStatus};
use crate::groups::{
    ensure_groups, group_identity, incoming_groups, normalize_references, read_groups,
    validate_code, GroupCodes, UNGROUPED,
};
use crate::{open_browser, start_session_with_tokens};
use crate::window_state::{self, Mode, Rect, WindowState};
use anyhow::Context;
use std::sync::OnceLock;
use zoom_auth::applink::{AppLink, RECEIVER_PORT};

#[path = "serve_groups.rs"]
mod serve_groups;
use serve_groups::{
    api_group_delete, api_group_rename, group_csv_commit, group_csv_preview, migrate_groups,
    save_group_references, save_groups,
};
#[cfg(test)]
#[path = "serve_groups_tests.rs"]
mod serve_groups_tests;
use zoom_auth::attempt::{Accepted, Generation, Started, RECEIVE_TIMEOUT};
use zoom_auth::{AuthError, TokenSet, TokenStore};

#[derive(Clone, Debug)]
enum AppEvent { Title(String), Focus, Window { mode: Option<Mode>, pinned: Option<bool> } }
static WINDOW: OnceLock<Mutex<Option<(tao::event_loop::EventLoopProxy<AppEvent>, WindowState)>>> = OnceLock::new();

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
struct User {
    #[serde(rename = "userId")]
    user_id: u32,
    name: String,
    host: bool,
    myself: bool,
    #[serde(rename = "waitingRoom")]
    waiting_room: bool,
    #[serde(rename = "audioMuted")]
    audio_muted: bool,
    #[serde(rename = "videoOn")]
    video_on: bool,
    #[serde(rename = "audioType", default)]
    audio_type: i32,
    #[serde(rename = "raisedHand")]
    raised_hand: bool,
    talking: bool,
    spotlighted: bool,
}
fn user(p: &Participant) -> User {
    let f = p.flags;
    User {
        user_id: p.user_id,
        name: p.name.clone(),
        host: f.host(),
        myself: f.myself(),
        waiting_room: f.in_waiting_room(),
        audio_muted: f.audio_muted(),
        video_on: f.video_on(),
        audio_type: p.audio_type,
        raised_hand: f.raised_hand(),
        talking: f.talking(),
        spotlighted: f.spotlighted(),
    }
}
#[derive(Clone, Serialize, Deserialize)]
struct Meeting {
    #[serde(rename = "instanceId")]
    instance_id: String,
    #[serde(rename = "meetingNumber")]
    meeting_number: String,
    topic: String,
    #[serde(rename = "meetingType")]
    meeting_type: i32,
    status: i32,
    #[serde(rename = "statusName")]
    status_name: String,
    #[serde(rename = "startedAt")]
    started_at: u64,
    myself: Option<User>,
    #[serde(rename = "isHost")]
    is_host: bool,
}
#[derive(Clone)]
struct LogEvent {
    seq: u64,
    at: u64,
    instance_id: String,
    kind: String,
    payload: Value,
}
impl LogEvent {
    fn wire(&self) -> Value {
        // Envelope fields are written last so a payload key can never replace them
        // (a payload `type` once turned feedback events into `"type":2`, and they were dropped).
        let mut v = if self.payload.is_object() { self.payload.clone() } else { json!({}) };
        let o = v.as_object_mut().expect("object");
        o.insert("type".into(), json!("event"));
        o.insert("seq".into(), json!(self.seq));
        o.insert("at".into(), json!(self.at));
        o.insert("instanceId".into(), json!(self.instance_id));
        o.insert("kind".into(), json!(self.kind));
        v
    }
}
#[derive(Default)]
struct Tracker {
    meeting: Option<Meeting>,
    seq: u64,
    users: Vec<User>,
    history: VecDeque<LogEvent>,
    connected: bool,
    root: Option<PathBuf>,
    file: Option<std::fs::File>,
    resume: Option<Resume>,
    last_touch: u64,
    role: String,
}
/// A companion restart within this window of the last event resumes the same instance.
const RESUME_WINDOW_MS: u64 = 15 * 60 * 1000;
#[derive(Clone, Serialize, Deserialize)]
struct Resume {
    #[serde(rename = "instanceId")]
    instance_id: String,
    #[serde(rename = "meetingNumber")]
    meeting_number: String,
    #[serde(rename = "startedAt")]
    started_at: u64,
    #[serde(rename = "lastSeq")]
    last_seq: u64,
    #[serde(rename = "lastSeenAt")]
    last_seen_at: u64,
}
impl Tracker {
    fn new(root: Option<PathBuf>) -> Self {
        let resume = root
            .as_ref()
            .and_then(|r| fs::read(r.join("current.json")).ok())
            .and_then(|b| serde_json::from_slice(&b).ok());
        Self {
            root,
            resume,
            ..Default::default()
        }
    }
    fn state(&self) -> Value {
        json!({"type":"state","meeting":self.meeting,"participants":self.users,"seqHead":self.seq,"at":now()})
    }
    fn emit(&mut self, kind: &str, payload: Value) -> Option<Value> {
        let m = self.meeting.as_ref()?;
        self.seq += 1;
        let e = LogEvent {
            seq: self.seq,
            at: now(),
            instance_id: m.instance_id.clone(),
            kind: kind.into(),
            payload,
        };
        if let Some(f) = self.file.as_mut() {
            let _ = writeln!(f, "{}", e.wire());
            let _ = f.flush();
        }
        self.write_current();
        self.history.push_back(e.clone());
        while self.history.len() > 10000 {
            self.history.pop_front();
        }
        Some(e.wire())
    }
    /// Persists the resume point (instance, last seq, last seen = now).
    fn write_current(&mut self) {
        if let (Some(root), Some(m)) = (&self.root, &self.meeting) {
            let current = Resume {
                instance_id: m.instance_id.clone(),
                meeting_number: m.meeting_number.clone(),
                started_at: m.started_at,
                last_seq: self.seq,
                last_seen_at: now(),
            };
            let _ = fs::write(
                root.join("current.json"),
                serde_json::to_vec_pretty(&current).unwrap_or_default(),
            );
            self.last_touch = now();
        }
    }
    /// Liveness heartbeat while a meeting is live: quiet meetings (no joins/leaves for
    /// longer than the resume window) must stay resumable after a companion restart.
    fn touch(&mut self) {
        if self.meeting.is_some() && now().saturating_sub(self.last_touch) >= 30_000 {
            self.write_current();
        }
    }
    fn start(
        &mut self,
        number: String,
        topic: String,
        mt: i32,
        st: i32,
        me: Option<User>,
    ) -> Option<Value> {
        if self.meeting.is_some() {
            return None;
        }
        let resumed = self.resume.take().filter(|r| {
            r.meeting_number == number && now().saturating_sub(r.last_seen_at) <= RESUME_WINDOW_MS
        });
        let started = resumed.as_ref().map(|r| r.started_at).unwrap_or_else(now);
        let id = resumed
            .as_ref()
            .map(|r| r.instance_id.clone())
            .unwrap_or_else(|| format!("pz-{number}-{started}"));
        let m = Meeting {
            instance_id: id.clone(),
            meeting_number: number.clone(),
            topic,
            meeting_type: mt,
            status: st,
            status_name: status::meeting_status_name(st),
            started_at: started,
            is_host: me.as_ref().is_some_and(|u| u.host),
            myself: me,
        };
        self.meeting = Some(m.clone());
        self.role = if m.is_host { "host" } else { "none" }.into();
        self.seq = resumed.as_ref().map(|r| r.last_seq).unwrap_or(0);
        self.prepare_log(&m);
        if resumed.is_some() {
            self.load_history(&m.instance_id);
        }
        let kind = if resumed.is_some() {
            "instance_resumed"
        } else {
            "instance_started"
        };
        self.emit(kind, json!({"meeting":m}))
    }
    /// Starts an instance and records the current participant list as a `sync_all`
    /// seed: the SDK's own SYNC_ALL usually arrives before INMEETING (no instance yet).
    fn start_with_snapshot(
        &mut self,
        number: String,
        topic: String,
        mt: i32,
        st: i32,
        me: Option<User>,
    ) -> Vec<Value> {
        let mut out: Vec<Value> = self.start(number, topic, mt, st, me).into_iter().collect();
        if !out.is_empty() {
            let users = self.users.clone();
            out.extend(self.emit(
                "users",
                json!({"action":"sync_all","users":users,"source":"snapshot"}),
            ));
        }
        out
    }
    fn prepare_log(&mut self, m: &Meeting) {
        if let Some(root) = self.root.as_ref() {
            let _ = fs::create_dir_all(root);
            let p = root.join(format!("{}.jsonl", m.instance_id));
            self.file = OpenOptions::new().create(true).append(true).open(p).ok();
        }
    }
    fn load_history(&mut self, id: &str) {
        let Some(root) = &self.root else { return };
        let Ok(contents) = fs::read_to_string(root.join(format!("{id}.jsonl"))) else {
            return;
        };
        for line in contents
            .lines()
            .rev()
            .take(10000)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
        {
            let Ok(v) = serde_json::from_str::<Value>(line) else {
                continue;
            };
            if v["instanceId"] != id {
                continue;
            }
            let (Some(seq), Some(at), Some(kind)) =
                (v["seq"].as_u64(), v["at"].as_u64(), v["kind"].as_str())
            else {
                continue;
            };
            let mut payload = v.clone();
            if let Some(o) = payload.as_object_mut() {
                for k in ["type", "seq", "at", "instanceId", "kind"] {
                    o.remove(k);
                }
            }
            self.history.push_back(LogEvent {
                seq,
                at,
                instance_id: id.into(),
                kind: kind.into(),
                payload,
            });
        }
    }
    fn end(&mut self, reason: &str) -> Option<Value> {
        let v = self.emit("instance_ended", json!({"reason":reason}));
        // An ended meeting must never be resumed: the next meeting is a new record,
        // even with the same meeting number (owner rule: no continuation after end).
        self.resume = None;
        if let Some(root) = &self.root {
            let _ = fs::remove_file(root.join("current.json"));
        }
        self.meeting = None;
        self.users.clear();
        self.file = None;
        v
    }
    fn split(&mut self) -> Vec<Value> {
        let Some(m) = self.meeting.clone() else { return vec![] };
        let users = self.users.clone();
        let mut out = self.end("manual_split").into_iter().collect::<Vec<_>>();
        self.users = users;
        while now() <= m.started_at { std::thread::sleep(Duration::from_millis(1)); }
        let mut started = self.start_with_snapshot(
            m.meeting_number, m.topic, m.meeting_type, m.status, m.myself,
        );
        out.append(&mut started);
        out
    }
    /// R-A3.3: after "lower all hands", diff the re-read participant list's hand flags
    /// against tracker state and log one `users` update with only the changed users.
    fn hand_flag_refresh(&mut self, fresh: Vec<User>) -> Vec<Value> {
        let mut changed = vec![];
        for u in fresh {
            if let Some(old) = self.users.iter_mut().find(|x| x.user_id == u.user_id) {
                if old.raised_hand != u.raised_hand {
                    old.raised_hand = u.raised_hand;
                    changed.push(old.clone());
                }
            }
        }
        if changed.is_empty() {
            return vec![];
        }
        self.emit("users", json!({"action":"update","users":changed,"source":"hand_refresh"}))
            .into_iter()
            .collect()
    }
    fn apply(
        &mut self,
        e: Event,
        meeting_data: Option<(String, String, i32, i32, Option<User>)>,
    ) -> Vec<Value> {
        let mut out = vec![];
        match e {
            Event::IpcStatus { code, message, .. } => {
                let c = code == status::IPC_STATUS_CONNECTED;
                self.connected = c;
                if let Some(v) = self.emit("ipc", json!({"connected":c,"detail":message})) {
                    out.push(v)
                } else {
                    out.push(json!({"type":"event","seq":self.seq,"at":now(),"instanceId":null,"kind":"ipc","connected":c,"detail":message}));
                }
            }
            Event::MeetingStatus { code, .. } => {
                let name = status::meeting_status_name(code);
                if let Some(v) =
                    self.emit("meeting_status", json!({"status":code,"statusName":name}))
                {
                    out.push(v)
                }
                if code != status::MEETING_STATUS_INMEETING && self.meeting.is_some() {
                    let r = match code {
                        7 => "ended",
                        6 => "failed",
                        _ => "left",
                    };
                    if let Some(v) = self.end(r) {
                        out.push(v)
                    }
                } else if code == status::MEETING_STATUS_INMEETING {
                    if let Some((num, topic, mt, st, me)) = meeting_data {
                        if self
                            .meeting
                            .as_ref()
                            .is_some_and(|m| m.meeting_number != num)
                        {
                            if let Some(v) = self.end("meeting_changed") {
                                out.push(v)
                            }
                        }
                        out.extend(self.start_with_snapshot(num, topic, mt, st, me));
                    }
                }
            }
            Event::UserStatus { action, users, .. } => {
                let us: Vec<_> = users.iter().map(user).collect();
                let leaving_hands: Vec<u32> = if action == 3 { users.iter().filter(|p| p.flags.raised_hand() || self.users.iter().any(|old| old.user_id == p.user_id && old.raised_hand)).map(|p| p.user_id).collect() } else { Vec::new() };
                let mut self_change = None;
                match action {
                    1 => self.users = us.clone(),
                    2 => {
                        for u in &us {
                            if let Some(old) =
                                self.users.iter_mut().find(|x| x.user_id == u.user_id)
                            {
                                *old = u.clone()
                            } else {
                                self.users.push(u.clone())
                            }
                        }
                    }
                    3 => {
                        let ids: Vec<_> = us.iter().map(|u| u.user_id).collect();
                        self.users.retain(|u| !ids.contains(&u.user_id));
                    }
                    4 => {
                        for u in &us {
                            if let Some(old) =
                                self.users.iter_mut().find(|x| x.user_id == u.user_id)
                            {
                                *old = u.clone()
                            } else {
                                self.users.push(u.clone())
                            }
                            if u.myself {
                                if let Some(m) = self.meeting.as_mut() {
                                    if m.myself.as_ref() != Some(u) || m.is_host != u.host {
                                        m.myself = Some(u.clone());
                                        m.is_host = u.host;
                                        self_change = Some(u.clone());
                                    }
                                }
                            }
                        }
                    }
                    _ => return out,
                };
                let a = match action {
                    1 => "sync_all",
                    2 => "add",
                    3 => "left",
                    4 => "update",
                    _ => return out,
                };
                if let Some(v) = self.emit("users", json!({"action":a,"users":us})) {
                    out.push(v)
                }
                for user_id in leaving_hands {
                    if let Some(v) = self.emit("hand", json!({"userId":user_id,"raised":false,"reason":"left"})) { out.push(v); }
                }
                if let Some(me) = self_change {
                    if let Some(v) =
                        self.emit("self_changed", json!({"myself":me,"isHost":me.host}))
                    {
                        out.push(v)
                    }
                    let effective = if me.host { "host" } else { &self.role };
                    if effective != self.role {
                        self.role = effective.to_owned();
                        if let Some(v) = self.emit("role_changed", json!({"role":self.role,"at":now()})) { out.push(v) }
                    }
                }
            }
            Event::AsyncResult { operation, code, value, .. } if operation == "GetUserRoleByUserID" && code == 1 => {
                let observed = match value { 1 => "host", 2 => "cohost", 3 | 4 | 5 => "attendee", _ => "none" };
                let effective = if self.meeting.as_ref().and_then(|m| m.myself.as_ref()).is_some_and(|me| me.host) { "host" } else { observed };
                if effective != self.role {
                    self.role = effective.into();
                    if let Some(v) = self.emit("role_changed", json!({"role":self.role,"at":now()})) { out.push(v) }
                }
            }
            Event::Other { name, value, .. }
                if name == "OnUserRaisedHand" || name == "OnUserLowerHand" =>
            {
                let id = value as u32;
                let raised = name == "OnUserRaisedHand";
                if let Some(user) = self.users.iter_mut().find(|user| user.user_id == id) {
                    user.raised_hand = raised;
                }
                if let Some(v) = self.emit("hand", json!({"userId":id,"raised":raised})) {
                    out.push(v)
                }
            }
            Event::Other { name, code, value, .. } if name == "OnEmojiFeedbackReceived" => {
                if code != 1 {
                    if let Some(v) = self.emit("feedback", json!({"userId":value as u32,"code":code})) { out.push(v) }
                }
            }
            Event::Other { name, code, value, .. } if name == "OnEmojiReactionReceived" => {
                if let Some(v) = self.emit("reaction", json!({"userId":value as u32,"code":code})) { out.push(v) }
            }
            Event::Other { name, .. } if name == "OnAllHandsLowered" => {
                if let Some(v) = self.emit("all_hands_lowered", json!({})) {
                    out.push(v)
                }
            }
            _ => {}
        }
        out
    }
}
fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}
fn meetings_dir() -> PathBuf {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join(attendflow_paths::APP_DIR)
        .join("meetings")
}
/// Page links the desktop window hands to the default browser. Anything else keeps
/// the in-app window behavior.
fn opens_in_browser(url: &str) -> bool {
    url == "https://marketplace.zoom.us/user/installed"
        || url.starts_with("https://ko-fi.com/")
        || url.starts_with("https://github.com/sponsors/")
}

fn origin_allowed(origin: Option<&str>, port: u16, allowed: &[String]) -> bool {
    let Some(o) = origin else { return false };
    o == format!("http://127.0.0.1:{port}")
        || o == format!("http://localhost:{port}")
        || allowed.iter().any(|a| a == o)
}
fn replay(t: &Tracker, instance: Option<&str>, since: Option<u64>) -> Vec<Value> {
    let current = t.meeting.as_ref().map(|m| m.instance_id.as_str());
    let same = current == instance;
    t.history
        .iter()
        .filter(|e| {
            Some(e.instance_id.as_str()) == current
                && (!same || since.is_none() || e.seq > since.unwrap())
        })
        .map(LogEvent::wire)
        .collect()
}
#[derive(Clone)]
struct App {
    proof: Arc<crate::proof_run::ProofShared>,
    tx: broadcast::Sender<Value>,
    tracker: Arc<Mutex<Tracker>>,
    session: Arc<Mutex<Option<Session>>>,
    shutdown: Arc<AtomicBool>,
    port: u16,
    allowed: Vec<String>,
    ui: Option<PathBuf>,
    log_dir: PathBuf,
    store: Arc<Store>,
    provider: Arc<dyn RecordProvider>,
    record_updates: Arc<Mutex<std::collections::HashMap<String, u64>>>,
    link: Arc<ZoomLink>,
}
trait BridgeEventSource: Send {
    fn recv_event(&self, timeout: Duration) -> Result<Event, mpsc::RecvTimeoutError>;
}
struct ChannelEventSource(mpsc::Receiver<Event>);
impl BridgeEventSource for ChannelEventSource {
    fn recv_event(&self, timeout: Duration) -> Result<Event, mpsc::RecvTimeoutError> {
        self.0.recv_timeout(timeout)
    }
}
async fn root(State(a): State<App>, uri: Uri) -> Response {
    if let Some(dir) = &a.ui {
        let path = uri.path().trim_start_matches('/');
        let safe = std::path::Path::new(path)
            .components()
            .all(|c| matches!(c, std::path::Component::Normal(_)));
        let file = if path.is_empty() {
            dir.join("index.html")
        } else if safe {
            dir.join(path)
        } else {
            dir.join("__invalid_path__")
        };
        if let Ok(bytes) = fs::read(&file) {
            let mime = mime_guess::from_path(&file)
                .first_or_octet_stream()
                .to_string();
            let mut r = (
                StatusCode::OK,
                [(axum::http::header::CONTENT_TYPE, mime)],
                bytes,
            )
                .into_response();
            if file.file_name().is_some_and(|x| x == "index.html") {
                r.headers_mut()
                    .insert("cache-control", "no-store".parse().unwrap());
            }
            return r;
        }
        if let Ok(bytes) = fs::read(dir.join("index.html")) {
            let mut r = (
                StatusCode::OK,
                [(axum::http::header::CONTENT_TYPE, "text/html; charset=utf-8")],
                bytes,
            )
                .into_response();
            r.headers_mut()
                .insert("cache-control", "no-store".parse().unwrap());
            return r;
        }
    }
    let s = a
        .tracker
        .lock()
        .unwrap()
        .state()
        .to_string()
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    Html(format!("<!doctype html><meta charset=utf-8><title>AttendFlow Desktop</title><h1>AttendFlow Desktop</h1><pre id=s>{}</pre><script>let s=document.querySelector('#s');let w=new WebSocket('ws://127.0.0.1:{}/bridge');w.onopen=()=>w.send(JSON.stringify({{type:'subscribe'}}));w.onmessage=e=>s.textContent+='\\n'+e.data</script>",s,a.port)).into_response()
}
async fn ws(State(a): State<App>, headers: HeaderMap, upgrade: WebSocketUpgrade) -> Response {
    let o = headers.get("origin").and_then(|v| v.to_str().ok());
    if !origin_allowed(o, a.port, &a.allowed) {
        return StatusCode::FORBIDDEN.into_response();
    }
    upgrade.on_upgrade(move |socket| client(socket, a))
}
async fn client(socket: WebSocket, a: App) {
    let (mut tx, mut rx) = socket.split();
    let hello = {
        let t = a.tracker.lock().unwrap();
        json!({"type":"hello","protocol":1,"companionVersion":env!("CARGO_PKG_VERSION"),"connected":t.connected,"instanceId":t.meeting.as_ref().map(|m|m.instance_id.clone()),"seqHead":t.seq})
    };
    if tx.send(Message::Text(hello.to_string())).await.is_err() {
        return;
    }
    let mut events: Option<broadcast::Receiver<Value>> = None;
    let mut cursor: Option<(String, u64)> = None;
    loop {
        tokio::select! {
            msg=rx.next()=>{
                let Some(Ok(Message::Text(text)))=msg else{break};
                let Ok(v)=serde_json::from_str::<Value>(&text)else{continue};
                match v["type"].as_str(){
                    Some("subscribe") => {
                        events.get_or_insert_with(|| a.tx.subscribe());
                        let (snapshot, replayed) = {
                            let t = a.tracker.lock().unwrap();
                            (t.state(), replay(&t, v["instanceId"].as_str(), v["sinceSeq"].as_u64()))
                        };
                        let meeting_id = snapshot["meeting"]["instanceId"].as_str().map(str::to_owned);
                        let seq_head = snapshot["seqHead"].as_u64().unwrap_or(0);
                        cursor = meeting_id.map(|id| (id, seq_head));
                        if tx.send(Message::Text(snapshot.to_string())).await.is_err() {
                            return;
                        }
                        let zoom = a.link.status.lock().unwrap().wire();
                        if tx.send(Message::Text(zoom.to_string())).await.is_err() {
                            return;
                        }
                        for event in replayed {
                            if tx.send(Message::Text(event.to_string())).await.is_err() {
                                return;
                            }
                        }
                        // Config read before this subscription may have missed a commit.
                        if tx.send(Message::Text(config_changed().to_string())).await.is_err() {
                            return;
                        }
                    },
                    Some("request")=>{
                        let id=v["id"].clone();let method=v["method"].as_str().unwrap_or("").to_owned();let params=v["params"].clone();let app=a.clone();
                        let result=tokio::task::spawn_blocking(move||request(&app,&method,&params)).await.unwrap_or_else(|e|Err(("internal",e.to_string())));
                        let r=match result{Ok(x)=>json!({"type":"reply","id":id,"ok":true,"result":x}),Err((c,m))=>json!({"type":"reply","id":id,"ok":false,"error":{"code":c,"message":m}})};
                        let _=tx.send(Message::Text(r.to_string())).await;
                    },_=>{}
                }
            },
            ev = async {
                match &mut events {
                    Some(events) => events.recv().await,
                    None => std::future::pending().await,
                }
            } => if let Ok(v)=ev{
                if v["type"]=="event" {
                    if let (Some(id),Some(seq))=(v["instanceId"].as_str(),v["seq"].as_u64()) {
                        if cursor.as_ref().is_some_and(|(old,last)|old==id&&seq<=*last){continue}
                        cursor=Some((id.to_owned(),seq));
                    }
                }
                if tx.send(Message::Text(v.to_string())).await.is_err(){break}
            }
        }
    }
}
fn request(a: &App, method: &str, p: &Value) -> Result<Value, (&'static str, String)> {
    if method == "getState" {
        return Ok(a.tracker.lock().unwrap().state());
    }
    let _m = a
        .tracker
        .lock()
        .unwrap()
        .meeting
        .clone()
        .ok_or(("not_in_meeting", "No active meeting".into()))?;
    let id = || {
        p["userId"]
            .as_u64()
            .and_then(|n| u32::try_from(n).ok())
            .ok_or(("bad_params", "userId must be a u32".into()))
    };
    let guard = a.session.lock().unwrap();
    let s = guard
        .as_ref()
        .ok_or(("internal", "SDK session is reconnecting".into()))?;
    let res = match method {
        "getState" => return Ok(a.tracker.lock().unwrap().state()),
        "getParticipants" => s
            .participants(MeetingInstance::Default)
            .map(|u| json!(u.iter().map(user).collect::<Vec<_>>())),
        "getWaitingRoom" => s
            .waiting_room(MeetingInstance::Default)
            .or_else(|_| Ok(Vec::new()))
            .map(|u| json!(u.iter().map(user).collect::<Vec<_>>())),
        "admit" => s
            .admit(MeetingInstance::Default, id()?)
            .map(|_| json!({"submitted":true})),
        "admitAll" => s
            .admit_all(MeetingInstance::Default)
            .map(|_| json!({"submitted":true})),
        "putIntoWaitingRoom" => s
            .put_into_waiting_room(MeetingInstance::Default, id()?)
            .map(|_| json!({"submitted":true})),
        "expel" => s
            .expel(MeetingInstance::Default, id()?)
            .map(|_| json!({"submitted":true})),
        _ => return Err(("not_supported", "Unknown method".into())),
    };
    res.map_err(|e| ("sdk_rejected", e.to_string()))
}

pub fn run(
    port: u16,
    ui: Option<PathBuf>,
    open: bool,
    allowed: Vec<String>,
    fake: bool,
) -> anyhow::Result<()> {
    let listener = bind_server(port)?;
    run_bound(listener, ui, open, allowed, fake, None)
}

fn bind_server(port: u16) -> anyhow::Result<std::net::TcpListener> {
    crate::link::bind_exclusive(port)
        .with_context(|| format!("could not bind port {port} (is AttendFlow Desktop already running?)"))
}

struct NativeStartup {
    ready: mpsc::SyncSender<App>,
    window_started: tokio::sync::oneshot::Receiver<()>,
}

fn run_bound(
    listener: std::net::TcpListener,
    ui: Option<PathBuf>,
    open: bool,
    allowed: Vec<String>,
    fake: bool,
    native: Option<NativeStartup>,
) -> anyhow::Result<()> {
    let port = listener.local_addr()?.port();
    let ui = ui.or_else(|| {
        std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|p| p.join("ui")))
    });
    let rt = tokio::runtime::Runtime::new()?;
    rt.block_on(async move {
        let listener = tokio::net::TcpListener::from_std(listener)?;
        let (tx, _) = broadcast::channel(1024);
        let data_dir = if fake {
            std::env::temp_dir().join(format!("attendflow-fake-{}", std::process::id()))
        } else {
            std::env::var_os("LOCALAPPDATA")
                .map(PathBuf::from)
                .unwrap_or_else(std::env::temp_dir)
                .join(attendflow_paths::APP_DIR)
        };
        let log_dir = if fake {
            data_dir.join("meetings")
        } else {
            meetings_dir()
        };
        let app = App {
            proof: Arc::new(crate::proof_run::ProofShared::default()),
            tx: tx.clone(),
            tracker: Arc::new(Mutex::new(Tracker::new(Some(log_dir.clone())))),
            session: Arc::new(Mutex::new(None)),
            shutdown: Arc::new(AtomicBool::new(false)),
            port,
            allowed,
            ui,
            store: Arc::new(Store::open(data_dir.join("data.db"))?),
            provider: Arc::new(EngineRecordProvider),
            record_updates: Arc::new(Mutex::new(std::collections::HashMap::new())),
            link: Default::default(),
            log_dir,
        };
        let (profile_revision, profiles) = app.store.get_doc("profiles")?;
        if !profiles.as_array().is_some_and(|rows| rows.iter().any(|p| p["id"] == "default-all")) {
            let mut rows=profiles.as_array().cloned().unwrap_or_default();
            rows.push(json!({"id":"default-all","name":"All participants","description":"Factory default profile","includedSubgroups":[],"lateAfterMinutes":10,"returnWindowMinutes":8,"meetingIds":[],"topicKeywords":[],"groupSortOrder":[],"active":true,"isDefault":true}));
            let _=app.store.put_doc("profiles",profile_revision,&json!(rows),now())?;
        }
        migrate_groups(&app.store)?;
        import_logs(&app, &app.log_dir);
        // A resume point is only valid for a meeting whose end was never recorded and
        // that was seen within the resume window; that one stays open for resumption.
        let keep = {
            let mut t = app.tracker.lock().unwrap();
            let ended = t.resume.as_ref().is_some_and(|r| {
                app.store
                    .meeting(&r.instance_id)
                    .ok()
                    .flatten()
                    .is_some_and(|m| !m["endedAt"].is_null())
            });
            let expired = t
                .resume
                .as_ref()
                .is_some_and(|r| now().saturating_sub(r.last_seen_at) > RESUME_WINDOW_MS);
            if ended || expired {
                t.resume = None;
            }
            t.resume.as_ref().map(|r| r.instance_id.clone())
        };
        // Every other still-open record belongs to a process that ended before this one.
        app.store.close_open_meetings_except(now(), keep.as_deref())?;
        if fake {
            seed_fake_meeting(&app);
        }
        if let Some(NativeStartup { ready, window_started }) = native {
            ready.send(app.clone()).map_err(|_| anyhow::anyhow!("window startup cancelled"))?;
            window_started.await.context("window startup cancelled")?;
        }
        let worker = app.clone();
        let stop = app.shutdown.clone();
        let worker_task = if fake {
            set_zoom(&app, ZoomStatus::new(ZoomState::Connected, "fake meeting"));
            None
        } else {
            Some(tokio::task::spawn_blocking(move || sdk_loop(worker)))
        };
        let url = format!("http://127.0.0.1:{port}/");
        if open {
            open_browser(&url)?;
        }
        let router = Router::new()
            .route("/bridge", get(ws))
            .merge(config_routes())
            .route("/api/names/pinyin", post(api_name_pinyin))
            .route("/api/meetings", get(api_meetings))
            .route("/api/live/new-record", post(api_new_record))
            .route("/api/live/proof", post(api_live_proof))
            .route("/api/meetings/:id/proof/:file", get(api_proof_file))
            .route("/api/zoom", get(api_zoom_status))
            .route("/api/proof/windows", get(api_proof_windows))
            .route("/api/window", get(api_window_get).post(api_window_post))
            .route("/api/zoom/sign-in", post(api_zoom_sign_in))
            .route("/api/zoom/sign-out", post(api_zoom_sign_out))
            .route("/api/records/export", get(api_export_records))
            .route("/api/records/import/preview", post(api_records_import_preview))
            .route("/api/records/import/commit", post(api_records_import_commit))
            .route("/api/records/delete", post(api_delete_records))
            .route(
                "/api/meetings/:id",
                get(api_meeting).delete(api_delete_meeting),
            )
            .route("/api/meetings/:id/events", get(api_events))
            .route("/api/meetings/:id/record", get(api_record))
            .route("/api/meetings/:id/export", get(api_record_export))
            .route(
                "/api/meetings/:id/state",
                get(api_get_state).put(api_put_state),
            )
            .route("/api/meetings/:id/reconciliation", post(api_reconciliation_decision))
            .merge(backup_routes())
            .fallback(get(root))
            .layer(axum::middleware::from_fn_with_state(app.clone(), host_guard))
            // App links have their own narrower Host/Origin rules and status codes.
            .merge(link_routes())
            .with_state(app);
        axum::serve(listener, router)
            .with_graceful_shutdown(async move {
                let _ = tokio::signal::ctrl_c().await;
                stop.store(true, Ordering::SeqCst);
            })
            .await?;
        if let Some(worker_task) = worker_task {
            let _ = worker_task.await;
        }
        Ok::<_, anyhow::Error>(())
    })?;
    Ok(())
}

fn config_routes() -> Router<App> {
    Router::new()
        .route("/api/config/:key", get(api_get_config).put(api_put_config))
        .route("/api/groups/rename", post(api_group_rename))
        .route("/api/groups/delete", post(api_group_delete))
        .route("/api/config/:key/import/preview", post(api_config_import_preview))
        .route("/api/config/:key/import/commit", post(api_config_import_commit))
        .route("/api/config/:key/export", get(api_config_export))
        .route("/api/profiles/import/preview", post(api_profiles_import_preview))
        .route("/api/profiles/import/commit", post(api_profiles_import_commit))
        .route("/api/config/example-data", post(api_example_data_commit))
}

fn backup_routes() -> Router<App> {
    Router::new()
        .route("/api/import/attendflow-backup", post(api_import_backup))
        .route("/api/import/attendflow-backup/preview", post(api_import_backup_preview))
        .route("/api/backup", get(api_export_backup).post(api_restore_backup))
        .route("/api/backup/preview", post(api_backup_preview))
        .route("/api/local-data", axum::routing::delete(api_clear_local_data))
}

pub fn app(connect: bool) -> anyhow::Result<()> {
    use tao::{
        event::{Event, StartCause, WindowEvent},
        event_loop::{ControlFlow, EventLoopBuilder},
        window::WindowBuilder,
    };
    let exe = std::env::current_exe()?;
    let ui = exe
        .parent()
        .unwrap_or_else(|| std::path::Path::new("."))
        .join("ui");
    let listener = bind_server(RECEIVER_PORT)?;
    let url = format!("http://127.0.0.1:{RECEIVER_PORT}/");
    let (ready, server_ready) = mpsc::sync_channel(1);
    let (window_started, window_ready) = tokio::sync::oneshot::channel();
    let native = NativeStartup { ready, window_started: window_ready };
    std::thread::spawn(move || {
        if let Err(e) = run_bound(listener, Some(ui), false, vec![], false, Some(native)) {
            log::error!("app server stopped: {e:#}");
        }
    });
    let app = server_ready.recv().context("app server failed during startup")?;
    let mut window_started = Some(window_started);
    let event_loop = EventLoopBuilder::<AppEvent>::with_user_event().build();
    let title_proxy = event_loop.create_proxy();
    let mut state = window_state::load(window_state_path());
    let proxy = event_loop.create_proxy();
    *WINDOW.get_or_init(|| Mutex::new(None)).lock().unwrap() = Some((proxy, state.clone()));
    // Icon resource 1 is embedded by build.rs (packaging/assets/app.ico).
    let icon = {
        use tao::platform::windows::IconExtWindows;
        tao::window::Icon::from_resource(1, None).ok()
    };
    let monitors: Vec<Rect> = event_loop.available_monitors().map(|m| {
        let scale=m.scale_factor(); let p=m.position(); let s=m.size();
        Rect { x:(p.x as f64/scale).round() as i32, y:(p.y as f64/scale).round() as i32, width:(s.width as f64/scale).round() as u32, height:(s.height as f64/scale).round() as u32 }
    }).collect();
    let saved = match state.mode { Mode::Full => state.full, Mode::Compact => state.compact };
    let restored = saved.filter(|r| window_state::usable(*r, &monitors));
    let (w,h) = restored.map(|r|(r.width,r.height)).unwrap_or_else(|| match state.mode { Mode::Full => window_state::full_default(), Mode::Compact => window_state::compact_default() });
    let mut builder = WindowBuilder::new()
        .with_title("AttendFlow Desktop")
        .with_window_icon(icon)
        .with_inner_size(tao::dpi::LogicalSize::new(w as f64, h as f64));
    if let Some(r) = restored { builder = builder.with_position(tao::dpi::LogicalPosition::new(r.x as f64, r.y as f64)); }
    let window = builder.build(&event_loop)?;
    window.set_always_on_top(state.pinned);
    window.set_min_inner_size(Some(match state.mode { Mode::Full => tao::dpi::LogicalSize::new(900.0,600.0), Mode::Compact => { let (w,h)=window_state::compact_min(); tao::dpi::LogicalSize::new(w as f64,h as f64) }}));
    // WebView2 profile in LOCALAPPDATA: the default (next to the exe) is read-only
    // when installed under Program Files or as an MSIX package.
    let mut web_context = wry::WebContext::new(
        std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .map(|d| d.join(attendflow_paths::APP_DIR).join("webview2")),
    );
    let _webview = wry::WebViewBuilder::new_with_web_context(&mut web_context)
        .with_url(&url)
        .with_new_window_req_handler(|url, _| {
            if opens_in_browser(&url) {
                if let Err(error) = open_browser(&url) {
                    log::info!("could not open the link in the browser: {error}");
                }
                wry::NewWindowResponse::Deny
            } else {
                wry::NewWindowResponse::Allow
            }
        })
        .with_document_title_changed_handler(move |title| {
            let _ = title_proxy.send_event(AppEvent::Title(title));
        })
        .with_download_started_handler(|download_url, suggested_path| {
            if !download_url.contains("/api/config/roster/export")
                && !download_url.contains("/api/config/aliases/export")
                && !download_url.contains("/api/config/groups/export")
            {
                return true;
            }
            let name = suggested_path
                .file_name()
                .map(|x| x.to_string_lossy().into_owned())
                .unwrap_or_else(|| "attendflow-export.csv".into());
            match rfd::FileDialog::new()
                .add_filter("CSV", &["csv"])
                .set_file_name(name)
                .save_file()
            {
                Some(path) => {
                    *suggested_path = path;
                    true
                }
                None => false,
            }
        })
        .with_download_completed_handler(|url, path, success| {
            if url.contains("/api/config/") && url.contains("/export") {
                if success {
                    log::info!(
                        "configuration CSV saved to {}",
                        path.map(|p| p.display().to_string()).unwrap_or_default()
                    );
                } else {
                    log::warn!("configuration CSV download failed");
                }
            }
        })
        .build(&window)?;
    let mut last_geometry_save = std::time::Instant::now();
    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;
        match event {
            Event::NewEvents(StartCause::Init) => {
                if let Some(started) = window_started.take() {
                    let _ = started.send(());
                    if connect {
                        connect_link(app.clone());
                    }
                }
            }
            Event::UserEvent(AppEvent::Focus) => {
                window.set_minimized(false);
                window.set_focus();
            }
            Event::UserEvent(AppEvent::Title(title)) => window.set_title(&title),
            Event::UserEvent(AppEvent::Window { mode, pinned }) => {
                if let Some(m) = mode {
                    if m != state.mode {
                        if let Some(r) = logical_window_rect(&window) { match state.mode { Mode::Full => state.full=Some(r), Mode::Compact => state.compact=Some(r) } }
                        let top = window.outer_position().ok().map(|p| { let s=window.current_monitor().map(|m|m.scale_factor()).unwrap_or(1.0); ( (p.x as f64/s).round() as i32, (p.y as f64/s).round() as i32) }).unwrap_or((0,0));
                        match m {
                            Mode::Compact => {
                                let z=window_state::compact_min(); window.set_min_inner_size(Some(tao::dpi::LogicalSize::new(z.0 as f64,z.1 as f64)));
                                let size=state.compact.map(|r|(r.width,r.height)).unwrap_or_else(window_state::compact_default);
                                window.set_inner_size(tao::dpi::LogicalSize::new(size.0 as f64,size.1 as f64));
                                window.set_outer_position(tao::dpi::LogicalPosition::new(top.0 as f64,top.1 as f64));
                            }
                            Mode::Full => {
                                let saved=state.full.filter(|r|window_state::usable(*r,&monitors));
                                if let Some(r)=saved { window.set_outer_position(tao::dpi::LogicalPosition::new(r.x as f64,r.y as f64)); window.set_inner_size(tao::dpi::LogicalSize::new(r.width as f64,r.height as f64)); }
                                else { let s=window_state::full_default(); window.set_inner_size(tao::dpi::LogicalSize::new(s.0 as f64,s.1 as f64)); }
                                window.set_min_inner_size(Some(tao::dpi::LogicalSize::new(900.0,600.0)));
                            }
                        }
                        state.mode=m;
                    }
                }
                if let Some(p) = pinned { window.set_always_on_top(p); state.pinned = p; }
                window_state::save(window_state_path(), &state);
                sync_window_state(&state);
            }
            Event::WindowEvent {
                event: WindowEvent::Moved(_) | WindowEvent::Resized(_),
                ..
            } => {
                if let Some(r)=logical_window_rect(&window) { match state.mode { Mode::Full=>state.full=Some(r), Mode::Compact=>state.compact=Some(r) } }
                if last_geometry_save.elapsed() >= Duration::from_secs(2) { window_state::save(window_state_path(),&state); sync_window_state(&state); last_geometry_save=std::time::Instant::now(); }
            }
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } => {
                if let Some(r)=logical_window_rect(&window) { match state.mode { Mode::Full=>state.full=Some(r), Mode::Compact=>state.compact=Some(r) } }
                window_state::save(window_state_path(),&state); sync_window_state(&state);
                *control_flow = ControlFlow::Exit;
            }
            _ => {}
        }
    });
}
fn sync_window_state(state: &WindowState) { if let Some((_, shared))=WINDOW.get_or_init(||Mutex::new(None)).lock().unwrap().as_mut() { *shared=state.clone(); } }
fn publish(a: &App, events: Vec<Value>) {
    let changed = events.iter().any(|e| {
        e["kind"] == "instance_started"
            || e["kind"] == "instance_resumed"
            || e["kind"] == "instance_ended"
    });
    let mut changed_id: Option<String> = None;
    for e in events {
        if e["type"] == "event" {
            if let Some(id) = e["instanceId"].as_str() {
                changed_id = Some(id.to_owned());
                let kind = e["kind"].as_str().unwrap_or("unknown");
                let mut payload = e.clone();
                if let Some(o) = payload.as_object_mut() {
                    for k in ["type", "seq", "at", "instanceId", "kind"] {
                        o.remove(k);
                    }
                }
                if matches!(kind, "instance_started" | "instance_resumed") {
                    if let Err(err) =
                        a.store
                            .upsert_meeting(&e["meeting"], None, e["seq"].as_u64().unwrap_or(0))
                    {
                        log::error!("persist meeting: {err}");
                    }
                    if kind == "instance_started" {
                        if let Err(err) = a.store.close_open_meetings_except(now(), Some(id)) {
                            log::error!("close previous meetings: {err}");
                        }
                    }
                } else if let Ok(Some(mut meta)) = a.store.meeting(id) {
                    if kind == "self_changed" {
                        meta["isHost"] = e["isHost"].clone();
                        meta["myself"] = e["myself"].clone();
                    }
                    let end = if kind == "instance_ended" {
                        Some((
                            e["at"].as_u64().unwrap_or_else(now),
                            e["reason"].as_str().unwrap_or("ended").to_owned(),
                        ))
                    } else {
                        None
                    };
                    if let Err(err) =
                        a.store
                            .upsert_meeting(&meta, end, e["seq"].as_u64().unwrap_or(0))
                    {
                        log::error!("update meeting: {err}");
                    }
                }
                if let Err(err) = a.store.append_event(
                    id,
                    e["seq"].as_u64().unwrap_or(0),
                    e["at"].as_u64().unwrap_or_else(now),
                    kind,
                    &payload,
                ) {
                    log::error!("persist event: {err}");
                }
            }
        }
        let _ = a.tx.send(e);
    }
    if let Some(id) = changed_id {
        emit_record_updated(a, &id);
    }
    if changed {
        let state = a.tracker.lock().unwrap().state();
        let _ = a.tx.send(state);
    }
}
fn meeting_data(a: &App) -> Option<(String, String, i32, i32, Option<User>)> {
    let g = a.session.lock().unwrap();
    let s = g.as_ref()?;
    if s.meeting_status(MeetingInstance::Default).ok() != Some(status::MEETING_STATUS_INMEETING) {
        return None;
    }
    let i = s.meeting_info(MeetingInstance::Default).ok()?;
    if i.meeting_number.is_empty() {
        return None;
    }
    let me = s.myself(MeetingInstance::Default).ok().map(|p| user(&p));
    Some((
        i.meeting_number,
        i.topic,
        i.meeting_type,
        status::MEETING_STATUS_INMEETING,
        me,
    ))
}
fn refresh_users(a: &App) {
    let g = a.session.lock().unwrap();
    let Some(s) = g.as_ref() else { return };
    if let Ok(mut ps) = s.participants(MeetingInstance::Default) {
        // GetParticipantsList already includes waiting-room users (flagged) for the host;
        // merge the waiting-room list without duplicating ids.
        for w in s.waiting_room(MeetingInstance::Default).unwrap_or_default() {
            if !ps.iter().any(|p| p.user_id == w.user_id) {
                ps.push(w);
            }
        }
        a.tracker.lock().unwrap().users = ps.iter().map(user).collect();
    }
}
fn refresh_hand_flags(a: &App) {
    let fresh = {
        let g = a.session.lock().unwrap();
        let Some(s) = g.as_ref() else { return };
        match s.participants(MeetingInstance::Default) {
            Ok(ps) => ps.iter().map(user).collect::<Vec<_>>(),
            Err(_) => return,
        }
    };
    let out = a.tracker.lock().unwrap().hand_flag_refresh(fresh);
    publish(a, out);
}
fn request_self_role(a: &App) {
    let id = a.tracker.lock().unwrap().meeting.as_ref()
        .and_then(|meeting| meeting.myself.as_ref()).map(|me| me.user_id);
    if let (Some(id), Some(session)) = (id, a.session.lock().unwrap().as_ref()) {
        let _ = session.user_role(MeetingInstance::Default, id);
    }
}

fn sdk_tokens(
    a: &App,
    revision: u64,
    store: &TokenStore,
    client_id: &str,
    force: bool,
    refresh: impl FnOnce(&str, &zoom_auth::Secret) -> Result<TokenSet, AuthError>,
) -> Result<TokenSet, AuthError> {
    let tokens = {
        let auth = a.link.auth.lock().unwrap();
        if !auth.sdk_current(revision) {
            return Err(AuthError::NotSignedIn);
        }
        store.load()?.ok_or(AuthError::NotSignedIn)?
    };
    if tokens.client_id != client_id {
        return Err(AuthError::Config(format!(
            "stored tokens belong to client_id {}, configured {client_id}; run `auth login`", tokens.client_id,
        )));
    }
    if !force && !tokens.is_expired(Duration::from_secs(120)) {
        return Ok(tokens);
    }
    let refresh_token = tokens.refresh_token.as_ref().ok_or(AuthError::NotSignedIn)?;
    let fresh = refresh(client_id, refresh_token).map_err(|error| match error {
        AuthError::TokenEndpoint { status, .. } => AuthError::TokenEndpoint {
            status,
            detail: "Zoom token refresh failed".into(),
        },
        AuthError::Http(_) => AuthError::Http("Zoom token refresh failed".into()),
        other => other,
    })?;
    let auth = a.link.auth.lock().unwrap();
    if !auth.sdk_current(revision) {
        return Err(AuthError::NotSignedIn);
    }
    store.save(&fresh)?;
    Ok(fresh)
}

fn set_sdk_zoom(a: &App, revision: u64, status: ZoomStatus) {
    let auth = a.link.auth.lock().unwrap();
    if auth.sdk_current(revision) {
        set_zoom(a, status);
    }
}

fn sdk_loop(a: App) {
    while !a.shutdown.load(Ordering::SeqCst) {
        let revision = {
            let auth = a.link.auth.lock().unwrap();
            if auth.sdk_current(auth.revision) {
                a.link.sign_out.store(false, Ordering::SeqCst);
                Some(auth.revision)
            } else {
                None
            }
        };
        let Some(revision) = revision else {
            std::thread::sleep(Duration::from_millis(100));
            continue;
        };
        let mut sdk_client_id = String::new();
        let mut pause_secs = 5;
        match start_session_with_tokens(|store, client_id| {
            sdk_client_id = client_id.into();
            sdk_tokens(&a, revision, store, client_id, false, zoom_auth::token::refresh)
        }) {
            Ok((session, rx)) => {
                let auth = a.link.auth.lock().unwrap();
                if !auth.sdk_current(revision) {
                    drop(auth);
                    let _ = session.shutdown();
                    continue;
                }
                set_zoom(&a, ZoomStatus::new(ZoomState::Connecting, ""));
                let rx = ChannelEventSource(rx);
                *a.session.lock().unwrap() = Some(session);
                drop(auth);
                let until = std::time::Instant::now() + Duration::from_secs(30);
                let (mut auth, mut ipc, mut retry) = (false, false, false);
                while std::time::Instant::now() < until
                    && !(auth && ipc)
                    && !retry
                    && !a.shutdown.load(Ordering::SeqCst)
                    && !a.link.sign_out.load(Ordering::SeqCst)
                {
                    if let Ok(e) = rx.recv_event(Duration::from_millis(200)) {
                        match &e {
                            Event::AuthResult { code, .. } => {
                                auth = *code == status::AUTH_RESULT_SUCCESS;
                                if !auth {
                                    retry = true;
                                    // VERIFY_USER_FAILED: Zoom Workplace is signed in as a different user.
                                    let reason = if *code == 2 {
                                        "account_mismatch"
                                    } else {
                                        "auth_failed"
                                    };
                                    pause_secs = 15;
                                    // A token that is unexpired but revoked (app removed on the Zoom
                                    // website) also fails here: if Zoom refuses a refresh, the grant is
                                    // gone and the user has to sign in again.
                                    let grant_gone = reason == "auth_failed"
                                        && matches!(
                                            zoom_auth::TokenStore::open_default()
                                                .and_then(|s| sdk_tokens(&a, revision, &s, &sdk_client_id, true, zoom_auth::token::refresh)),
                                            Err(zoom_auth::AuthError::NotSignedIn)
                                                | Err(zoom_auth::AuthError::TokenEndpoint {
                                                    status: 400..=499,
                                                    ..
                                                })
                                        );
                                    if grant_gone {
                                        let auth = a.link.auth.lock().unwrap();
                                        if auth.sdk_current(revision) {
                                            if let Ok(store) = TokenStore::open_default() {
                                                let _ = store.clear();
                                            }
                                            set_zoom(
                                                &a,
                                                ZoomStatus::new(ZoomState::SignedOut, status::auth_result_name(*code))
                                                    .with_reason("session_expired"),
                                            );
                                        }
                                        pause_secs = 2;
                                    } else {
                                        set_sdk_zoom(
                                            &a,
                                            revision,
                                            ZoomStatus::new(
                                                ZoomState::Error,
                                                status::auth_result_name(*code),
                                            )
                                            .with_reason(reason),
                                        );
                                    }
                                }
                            }
                            Event::IpcStatus { code, .. } => {
                                ipc = *code == status::IPC_STATUS_CONNECTED;
                                if *code == 1 || *code == 3 {
                                    retry = true;
                                    // CONNECT_TIMEOUT is also what Zoom Workplace answers when it is
                                    // signed out or signed in as a different user than the token's.
                                    set_sdk_zoom(
                                        &a,
                                        revision,
                                        ZoomStatus::new(
                                            ZoomState::Error,
                                            status::ipc_status_name(*code),
                                        )
                                        .with_reason("ipc_timeout"),
                                    );
                                    pause_secs = 15;
                                }
                            }
                            _ => {}
                        }
                        let out = a.tracker.lock().unwrap().apply(e, None);
                        publish(&a, out);
                    }
                }
                if !(auth && ipc) && !retry && !a.link.sign_out.load(Ordering::SeqCst) {
                    // Neither success nor an explicit failure within 30 s.
                    let st = if crate::zoom_workplace_running() {
                        ZoomStatus::new(ZoomState::Error, "no response from Zoom Workplace")
                            .with_reason("ipc_timeout")
                    } else {
                        ZoomStatus::new(ZoomState::ZoomNotRunning, "")
                    };
                    set_sdk_zoom(&a, revision, st);
                }
                if auth && ipc && !retry && !a.link.sign_out.load(Ordering::SeqCst) {
                    set_sdk_zoom(&a, revision, ZoomStatus::new(ZoomState::Connected, ""));
                    // The SDK toolkits remain null just after IPC connect; let the SYNC_ALL/status burst arrive first.
                    let burst = std::time::Instant::now() + Duration::from_secs(5);
                    while std::time::Instant::now() < burst && !a.shutdown.load(Ordering::SeqCst)
                        && !a.link.sign_out.load(Ordering::SeqCst) {
                        if let Ok(e) = rx.recv_event(Duration::from_millis(100)) {
                            let data = if matches!(e,Event::MeetingStatus{code,..} if code==status::MEETING_STATUS_INMEETING)
                            {
                                meeting_data(&a)
                            } else {
                                None
                            };
                            if data.is_some() {
                                refresh_users(&a);
                            }
                            let out = a.tracker.lock().unwrap().apply(e, data);
                            publish(&a, out);
                        }
                    }
                    if let Some(data) = meeting_data(&a) {
                        refresh_users(&a);
                        let mut t = a.tracker.lock().unwrap();
                        if t.meeting.is_none() {
                            let out = t.start_with_snapshot(data.0, data.1, data.2, data.3, data.4);
                            drop(t);
                            publish(&a, out);
                        }
                    }
                    request_self_role(&a);
                    // A meeting can begin (or the toolkits become ready) after connect:
                    // INMEETING / user activity arms a start attempt, retried once per second.
                    let mut want_start = false;
                    let mut last_try = std::time::Instant::now() - Duration::from_secs(5);
                    let mut last_role_request = std::time::Instant::now();
                    loop {
                        if a.shutdown.load(Ordering::SeqCst)
                            || a.link.sign_out.load(Ordering::SeqCst)
                        {
                            break;
                        }
                        let no_meeting = {
                            let mut t = a.tracker.lock().unwrap();
                            t.touch();
                            t.meeting.is_none()
                        };
                        if !no_meeting && last_role_request.elapsed() >= Duration::from_secs(30) {
                            request_self_role(&a);
                            last_role_request = std::time::Instant::now();
                        }
                        if no_meeting && want_start && last_try.elapsed() >= Duration::from_secs(1)
                        {
                            last_try = std::time::Instant::now();
                            if let Some(d) = meeting_data(&a) {
                                refresh_users(&a);
                                let out = a
                                    .tracker
                                    .lock()
                                    .unwrap()
                                    .start_with_snapshot(d.0, d.1, d.2, d.3, d.4);
                                publish(&a, out);
                                want_start = false;
                            }
                        }
                        match rx.recv_event(Duration::from_millis(250)) {
                            Ok(e) => {
                                let lost = matches!(&e,Event::IpcStatus{code,..} if *code!=status::IPC_STATUS_CONNECTED);
                                match &e {
                                    Event::MeetingStatus { code, .. } => {
                                        want_start = *code == status::MEETING_STATUS_INMEETING;
                                    }
                                    Event::UserStatus { .. } if no_meeting => want_start = true,
                                    _ => {}
                                }
                                // Ask for our role only when the update touches us (or is a full sync), not for every participant event.
                                let role_may_change = matches!(&e, Event::UserStatus { action, users, .. } if *action == 1 || users.iter().any(|u| u.flags.myself()));
                                let all_hands_lowered = matches!(&e, Event::Other { name, .. } if name == "OnAllHandsLowered");
                                match &e {
                                    Event::AsyncResult { operation, code, value, .. } if matches!(operation.as_str(), "GetMeetingViewType" | "Switch2MeetingView" | "Switch2WallViewPrevOrNextPage") => {
                                        if operation == "GetMeetingViewType" && *code == 1 { a.proof.observe_view(*value as i32); }
                                        a.proof.push_result(operation.clone(), *code, *value);
                                    }
                                    Event::Other { name, code, .. } if name == "OnMeetingViewTypeChange" => a.proof.observe_view(*code),
                                    _ => {}
                                }
                                let out = a.tracker.lock().unwrap().apply(e, None);
                                publish(&a, out);
                                if role_may_change { request_self_role(&a); }
                                if all_hands_lowered { refresh_hand_flags(&a); }
                                if lost {
                                    set_sdk_zoom(
                                        &a,
                                        revision,
                                        ZoomStatus::new(
                                            ZoomState::Connecting,
                                            "connection to Zoom Workplace lost",
                                        ),
                                    );
                                    pause_secs = 2;
                                    break;
                                }
                            }
                            Err(mpsc::RecvTimeoutError::Timeout) => {}
                            Err(_) => {
                                break;
                            }
                        }
                    }
                }
                if let Some(s) = a.session.lock().unwrap().take() {
                    let _ = s.shutdown();
                }
            }
            Err(e) => {
                // Logged at info level by set_zoom when the status changes; retries repeat every few seconds.
                log::debug!("serve session unavailable: {e:#}");
                let (st, clear_tokens) = classify_start_error(&e);
                let auth = a.link.auth.lock().unwrap();
                if auth.sdk_current(revision) {
                    if clear_tokens {
                        if let Ok(store) = TokenStore::open_default() {
                            let _ = store.clear();
                        }
                    }
                    if st.state == ZoomState::Error {
                        pause_secs = 15;
                    }
                    let reason = a.link.status.lock().unwrap().reason;
                    if !reason.starts_with("sign_in_") {
                        set_zoom(&a, st);
                    }
                }
                drop(auth);
                let event = Event::IpcStatus {
                    code: 1,
                    message: e.to_string(),
                    thread_id: 0,
                };
                let out = a.tracker.lock().unwrap().apply(event, None);
                publish(&a, out);
            }
        }
        for _ in 0..pause_secs * 10 {
            if a.shutdown.load(Ordering::SeqCst) || a.link.wake.swap(false, Ordering::SeqCst) {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    if let Some(s) = a.session.lock().unwrap().take() {
        let _ = s.shutdown();
    }
}

/// DNS-rebinding guard: a page on another domain that resolves to 127.0.0.1 is
/// same-origin with itself, so browsers send no Origin on its GETs; its Host
/// header still names the attacker's domain. Requests without a Host header
/// (non-browser clients, tests) pass; `--allow-origin` hosts (the Vite dev proxy
/// keeps `Host: localhost:5173`) are allowed too.
fn host_allowed(host: Option<&str>, port: u16, allowed: &[String]) -> bool {
    match host {
        None => true,
        Some(h) => {
            h == format!("127.0.0.1:{port}")
                || h == format!("localhost:{port}")
                || allowed
                    .iter()
                    .any(|o| o.split_once("://").map(|(_, rest)| rest) == Some(h))
        }
    }
}

async fn host_guard(
    State(a): State<App>,
    req: axum::extract::Request,
    next: axum::middleware::Next,
) -> Response {
    let host = req.headers().get("host").and_then(|v| v.to_str().ok());
    if !host_allowed(host, a.port, &a.allowed) {
        return StatusCode::MISDIRECTED_REQUEST.into_response();
    }
    next.run(req).await
}

/// State-changing Zoom endpoints require a same-app Origin (browsers always send
/// one on POST), so another website cannot sign the user in or out.
fn strict_origin(a: &App, h: &HeaderMap) -> Option<Response> {
    let o = h.get("origin").and_then(|v| v.to_str().ok());
    (!origin_allowed(o, a.port, &a.allowed)).then(|| StatusCode::FORBIDDEN.into_response())
}

async fn api_zoom_status(State(a): State<App>, headers: HeaderMap) -> Response {
    if let Some(r) = api_origin(&a, &headers) {
        return r;
    }
    Json(a.link.status.lock().unwrap().wire()).into_response()
}

async fn api_proof_windows(State(a): State<App>, headers: HeaderMap) -> Response {
    if let Some(r) = api_origin(&a, &headers) { return r; }
    let candidates = crate::capture::list_zoom_windows();
    Json(proof_windows_json(&candidates)).into_response()
}

fn proof_windows_json(candidates: &[crate::capture::WindowCandidate]) -> Value {
    let picked = crate::capture::pick_meeting_window(candidates).map(|c| c.hwnd);
    json!({"windows": candidates.iter().map(|c| json!({
        "pid": c.pid, "process": c.process, "class": c.class, "title": c.title,
        "size": {"width": c.width, "height": c.height}, "minimized": c.minimized,
        "visible": c.visible, "picked": Some(c.hwnd) == picked
    })).collect::<Vec<_>>() })
}

#[cfg(test)]
mod proof_windows_tests {
    use super::proof_windows_json;
    use crate::capture::WindowCandidate;
    #[test]
    fn proof_windows_json_marks_picked_and_reports_window_fields() {
        let candidate = WindowCandidate { hwnd: 9, pid: 42, process: "Zoom.exe".into(), class: "VideoFrameWnd".into(), title: "Reunión 中文".into(), width: 640, height: 480, minimized: false, visible: true };
        let value = proof_windows_json(&[candidate]);
        assert_eq!(value["windows"][0]["picked"], true);
        assert_eq!(value["windows"][0]["pid"], 42);
        assert_eq!(value["windows"][0]["size"]["width"], 640);
        assert_eq!(value["windows"][0]["title"], "Reunión 中文");
    }
}

fn window_json(state: &WindowState) -> Value { json!({"available":true,"mode":state.mode,"pinned":state.pinned}) }
fn apply_request(state: &mut WindowState, mode: Option<Mode>, pinned: Option<bool>) -> bool {
    let before = state.clone();
    if let Some(mode) = mode { state.mode = mode; }
    if let Some(pinned) = pinned { state.pinned = pinned; }
    *state != before
}
async fn api_window_get() -> Response {
    let guard = WINDOW.get_or_init(|| Mutex::new(None)).lock().unwrap();
    match guard.as_ref() { Some((_, state)) => Json(window_json(state)).into_response(), None => Json(json!({"available":false,"mode":"full","pinned":false})).into_response() }
}
#[derive(Deserialize)] struct WindowRequest { mode: Option<Mode>, pinned: Option<bool> }
async fn api_window_post(headers: HeaderMap, Json(request): Json<WindowRequest>) -> Response {
    let Some(origin) = headers.get("origin").and_then(|v| v.to_str().ok()) else { return StatusCode::FORBIDDEN.into_response(); };
    if !origin.starts_with("http://127.0.0.1:47812") && !origin.starts_with("http://localhost:47812") { return StatusCode::FORBIDDEN.into_response(); }
    let mut guard = WINDOW.get_or_init(|| Mutex::new(None)).lock().unwrap();
    let Some((proxy, state)) = guard.as_mut() else { return (StatusCode::CONFLICT, Json(json!({"error":"no_window"}))).into_response(); };
    let changed = apply_request(state, request.mode, request.pinned);
    if changed { let _ = proxy.send_event(AppEvent::Window { mode: request.mode, pinned: request.pinned }); window_state::save(window_state_path(), state); }
    Json(window_json(state)).into_response()
}
fn window_state_path() -> PathBuf { attendflow_paths::local_dir().unwrap_or_else(std::env::temp_dir).join("window.json") }
fn logical_window_rect(window: &tao::window::Window) -> Option<Rect> {
    let scale=window.current_monitor().map(|m|m.scale_factor()).unwrap_or(1.0);
    let p=window.outer_position().ok()?; let s=window.inner_size();
    if s.width==0 || s.height==0 { return None; }
    Some(Rect{x:(p.x as f64/scale).round() as i32,y:(p.y as f64/scale).round() as i32,width:(s.width as f64/scale).round() as u32,height:(s.height as f64/scale).round() as u32})
}

#[cfg(test)]
mod window_route_tests {
    use super::*;
    use axum::body::Body;
    use http_body_util::BodyExt;
    use tower::ServiceExt;
    #[test]
    fn apply_request_changes_only_requested_values() {
        let mut state = WindowState::default();
        assert!(apply_request(&mut state, Some(Mode::Compact), Some(true)));
        assert_eq!(state.mode, Mode::Compact);
        assert!(state.pinned);
        assert!(!apply_request(&mut state, None, None));
    }
    #[tokio::test]
    async fn window_route_unavailable_without_native_window() {
        *WINDOW.get_or_init(|| Mutex::new(None)).lock().unwrap() = None;
        let app = Router::new().route("/api/window", get(api_window_get).post(api_window_post));
        let response = app.clone().oneshot(axum::http::Request::builder().uri("/api/window").body(Body::empty()).unwrap()).await.unwrap();
        let body = response.into_body().collect().await.unwrap().to_bytes();
        let value: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(value["available"], false);
        let response = app.oneshot(axum::http::Request::builder().method("POST").uri("/api/window").header("origin", "http://127.0.0.1:47812").header("content-type", "application/json").body(Body::from("{\"pinned\":true}")).unwrap()).await.unwrap();
        assert_eq!(response.status(), StatusCode::CONFLICT);
    }
}

fn focus_window() {
    if let Some((proxy, _)) = WINDOW.get_or_init(|| Mutex::new(None)).lock().unwrap().as_ref() {
        let _ = proxy.send_event(AppEvent::Focus);
    }
}

fn connect_link(a: App) {
    focus_window();
    std::thread::spawn(move || sign_in(&a, true));
}

fn link_routes() -> Router<App> {
    Router::new().route("/api/link", post(api_link))
}

async fn api_link(State(a): State<App>, request: axum::extract::Request) -> Response {
    match crate::link::read_link(request, a.port).await {
        Ok(AppLink::Connect) => {
            connect_link(a);
            crate::link::success("connect")
        }
        Ok(AppLink::Focus) => {
            focus_window();
            crate::link::success("focus")
        }
        Ok(AppLink::OAuthCallback(callback)) => {
            let accepted = {
                let mut auth = a.link.auth.lock().unwrap();
                auth.attempts.accept_web(callback).map(|accepted| handle_callback(&a, accepted))
            };
            match accepted {
                Ok(()) => {
                    focus_window();
                    crate::link::success("oauth_callback")
                }
                Err(error) => crate::link::rejected(error),
            }
        }
        Err(status) => crate::link::read_error(status),
    }
}

async fn api_zoom_sign_in(State(a): State<App>, headers: HeaderMap) -> Response {
    if let Some(r) = strict_origin(&a, &headers) {
        return r;
    }
    match tokio::task::spawn_blocking(move || sign_in(&a, false)).await {
        Ok(response) => response,
        Err(error) => api_error(error),
    }
}

fn sign_in(a: &App, only_if_signed_out: bool) -> Response {
    start_sign_in(
        a,
        Config::load,
        |cfg| only_if_signed_out && signed_in(cfg),
        open_browser,
    )
}

fn signed_in(cfg: &Config) -> bool {
    TokenStore::open_default().and_then(|store| store.load()).is_ok_and(|tokens| {
        tokens.is_some_and(|tokens| tokens.client_id == cfg.client_id
            && (!tokens.is_expired(Duration::ZERO) || tokens.refresh_token.is_some()))
    })
}

fn start_sign_in(
    a: &App,
    load: impl FnOnce() -> anyhow::Result<Config>,
    already_signed_in: impl FnOnce(&Config) -> bool,
    open: impl FnOnce(&str) -> Result<(), AuthError>,
) -> Response {
    let mut auth = a.link.auth.lock().unwrap();
    if auth.signing_out {
        return (StatusCode::CONFLICT, Json(json!({"error":"signing_out"}))).into_response();
    }
    let now = Instant::now();
    if auth.attempts.expire_waiting(now) {
        sign_in_failed(a, &AuthError::SignInTimeout);
    }
    if let Some((generation, url)) = auth.attempts.waiting_url(now) {
        drop(auth);
        return launch_sign_in_browser(a, generation, url.expose(), true, open);
    }
    if auth.attempts.is_active() {
        return (StatusCode::ACCEPTED, Json(json!({"started":false}))).into_response();
    }
    let cfg = match load() {
        Ok(cfg) => cfg,
        Err(e) => return api_error(e),
    };
    if cfg.mode() == zoom_auth::attempt::Mode::Web && a.port != RECEIVER_PORT {
        return (StatusCode::CONFLICT, Json(json!({"error":"web_sign_in_needs_port_47812"}))).into_response();
    }
    if cfg.client_id.is_empty() {
        return (StatusCode::CONFLICT, Json(json!({"error":"not_configured"}))).into_response();
    }
    if already_signed_in(&cfg) {
        return (StatusCode::ACCEPTED, Json(json!({"started":false}))).into_response();
    }
    let started = match auth.attempts.begin(&cfg.oauth(), cfg.mode(), RECEIVE_TIMEOUT) {
        Ok(Some(started)) => started,
        Ok(None) => return (StatusCode::ACCEPTED, Json(json!({"started":false}))).into_response(),
        Err(error) => {
            sign_in_failed(a, &error);
            return (StatusCode::CONFLICT, Json(json!({"error":"sign_in_failed"}))).into_response();
        }
    };
    auth.revision += 1;
    a.link.sign_out.store(true, Ordering::SeqCst);
    set_zoom(a, ZoomStatus::new(ZoomState::SigningIn, ""));
    drop(auth);

    let Started { generation, authorize_url, deadline, loopback } = started;
    let worker_app = a.clone();
    std::thread::spawn(move || {
        let error = if let Some(loopback) = loopback {
            match loopback.wait(|outcome| {
                let mut auth = worker_app.link.auth.lock().unwrap();
                let accepted = auth.attempts.accept_loopback(generation, outcome).ok()?;
                handle_callback(&worker_app, accepted);
                Some(())
            }) {
                Ok(Some(())) => {
                    focus_window();
                    return;
                }
                Ok(None) => AuthError::SignInTimeout,
                Err(error) => error,
            }
        } else {
            std::thread::sleep(deadline.saturating_duration_since(Instant::now()));
            AuthError::SignInTimeout
        };
        fail_waiting(&worker_app, generation, &error);
    });
    launch_sign_in_browser(a, generation, authorize_url.expose(), false, open)
}

fn launch_sign_in_browser(
    a: &App,
    generation: Generation,
    url: &str,
    reopened: bool,
    open: impl FnOnce(&str) -> Result<(), AuthError>,
) -> Response {
    let failed = match open(url) {
        Ok(()) => {
            a.link.auth.lock().unwrap().browser_opened = Some(generation);
            false
        }
        // A failed reopen leaves the attempt waiting: the earlier Zoom tab can still finish it.
        Err(_) if reopened => a.link.auth.lock().unwrap().attempts.waiting_url(Instant::now())
            .is_some_and(|(waiting, _)| waiting == generation),
        // A failed first launch ends the attempt unless a concurrent reopen showed the page.
        Err(error) => {
            let mut auth = a.link.auth.lock().unwrap();
            if auth.browser_opened != Some(generation) && auth.attempts.fail_waiting(generation) {
                sign_in_failed(a, &error);
                true
            } else {
                false
            }
        }
    };
    if failed {
        return (StatusCode::CONFLICT, Json(json!({"error":"sign_in_failed"}))).into_response();
    }
    let body = if reopened {
        json!({"started":true,"reopened":true})
    } else {
        json!({"started":true})
    };
    (StatusCode::ACCEPTED, Json(body)).into_response()
}

fn fail_waiting(a: &App, generation: Generation, error: &AuthError) -> bool {
    let mut auth = a.link.auth.lock().unwrap();
    if auth.attempts.fail_waiting(generation) {
        sign_in_failed(a, error);
        true
    } else {
        false
    }
}

fn sign_in_failed(a: &App, error: &AuthError) {
    let (reason, detail) = match error {
        AuthError::Denied => ("sign_in_denied", "Zoom sign-in was denied."),
        AuthError::SignInTimeout => ("sign_in_timeout", "Timed out waiting for Zoom sign-in."),
        _ => ("sign_in_failed", "Zoom sign-in failed."),
    };
    set_zoom(a, ZoomStatus::new(ZoomState::SignedOut, detail).with_reason(reason));
}

// The caller holds the auth lock through this transition and its UI update.
fn handle_callback(a: &App, accepted: Accepted) {
    match accepted {
        Accepted::Denied => sign_in_failed(a, &AuthError::Denied),
        Accepted::Exchange(exchange) => {
            let a = a.clone();
            std::thread::spawn(move || {
                let generation = exchange.generation;
                let result = exchange.run();
                let mut auth = a.link.auth.lock().unwrap();
                match auth.attempts.finish_exchange(generation, result, |tokens| {
                    TokenStore::open_default()?.save(tokens)
                }) {
                    Some(Ok(tokens)) if !tokens.has_scope(zoom_auth::PLUGIN_SDK_SCOPE) => set_zoom(
                        &a, ZoomStatus::new(ZoomState::Error, "").with_reason("missing_scope"),
                    ),
                    Some(Ok(_)) => {
                        set_zoom(&a, ZoomStatus::new(ZoomState::Connecting, ""));
                        a.link.wake.store(true, Ordering::SeqCst);
                    }
                    Some(Err(error)) => sign_in_failed(&a, &error),
                    None => {}
                }
            });
        }
    }
}

/// Deletes local tokens, drops the SDK session and attempts to revoke Zoom access.
/// Attendance data stays on this computer.
async fn api_zoom_sign_out(State(a): State<App>, headers: HeaderMap) -> Response {
    if let Some(r) = strict_origin(&a, &headers) {
        return r;
    }
    let res = tokio::task::spawn_blocking(move || sign_out(&a)).await;
    match res {
        Ok(Ok(revoked)) => Json(json!({"revoked":revoked})).into_response(),
        Ok(Err(e)) => api_error(e),
        Err(e) => api_error(e),
    }
}

fn sign_out(a: &App) -> Result<bool, AuthError> {
    let tokens = {
        let mut auth = a.link.auth.lock().unwrap();
        if auth.signing_out {
            return Ok(false);
        }
        auth.attempts.invalidate();
        auth.revision += 1;
        a.link.sign_out.store(true, Ordering::SeqCst);
        set_zoom(a, ZoomStatus::new(ZoomState::SignedOut, ""));
        a.link.wake.store(true, Ordering::SeqCst);
        let store = TokenStore::open_default()?;
        let tokens = store.load().ok().flatten();
        store.clear()?;
        auth.signing_out = true;
        tokens
    };
    // A slow revoke does not block callbacks or allow a stale exchange to save.
    let revoked = tokens.as_ref().is_some_and(zoom_auth::revoke_grant);
    a.link.auth.lock().unwrap().signing_out = false;
    Ok(revoked)
}

/// Updates the Zoom connection status and pushes it to the UI when it changed.
fn set_zoom(a: &App, st: ZoomStatus) {
    let mut cur = a.link.status.lock().unwrap();
    if *cur != st {
        log::info!(
            "zoom status: {} {} {}",
            st.state.as_str(),
            st.reason,
            st.detail
        );
        let _ = a.tx.send(st.wire());
        *cur = st;
    }
}

#[cfg(test)]
#[path = "serve_link_tests.rs"]
mod serve_link_tests;

#[cfg(test)]
mod tests {
    use super::*;
    struct FakeBridgeEventSource(mpsc::Receiver<Event>);
    impl BridgeEventSource for FakeBridgeEventSource {
        fn recv_event(&self, timeout: Duration) -> Result<Event, mpsc::RecvTimeoutError> {
            self.0.recv_timeout(timeout)
        }
    }
    #[test]
    fn host_guard_blocks_rebinding() {
        assert!(host_allowed(Some("127.0.0.1:47812"), 47812, &[]));
        assert!(host_allowed(Some("localhost:47812"), 47812, &[]));
        assert!(host_allowed(None, 47812, &[]));
        assert!(!host_allowed(Some("evil.test:47812"), 47812, &[]));
        assert!(!host_allowed(Some("127.0.0.1:1"), 47812, &[]));
        let dev = ["http://localhost:5173".to_string()];
        assert!(host_allowed(Some("localhost:5173"), 47812, &dev));
        assert!(!host_allowed(Some("localhost:5174"), 47812, &dev));
    }
    #[test]
    fn only_known_links_open_in_browser() {
        assert!(opens_in_browser("https://marketplace.zoom.us/user/installed"));
        assert!(opens_in_browser("https://ko-fi.com/example"));
        assert!(opens_in_browser("https://github.com/sponsors/example"));
        assert!(!opens_in_browser("http://ko-fi.com/example"));
        assert!(!opens_in_browser("https://ko-fi.com.evil.test/example"));
        assert!(!opens_in_browser("https://github.com/example"));
        assert!(!opens_in_browser("https://marketplace.zoom.us/other"));
        assert!(!opens_in_browser("http://127.0.0.1:47812/"));
    }
    #[test]
    fn origin_whitelist() {
        assert!(origin_allowed(Some("http://localhost:47812"), 47812, &[]));
        assert!(!origin_allowed(Some("https://evil.test"), 47812, &[]));
        assert!(origin_allowed(
            Some("http://localhost:5173"),
            47812,
            &["http://localhost:5173".into()]
        ));
    }
    // Ported cases from AttendFlow roster-import.test.ts and alias-import.test.ts:
    // BOM/GB18030 decoding, full-width comma, added rows, invalid nickname targets.
    #[test]
    fn roster_alias_import_csv_decoding_cases() {
        assert_eq!(
            decode_config_csv_bytes("\u{feff}id，姓名\r\n1，张三".as_bytes()),
            "id，姓名\r\n1，张三"
        );
        assert_eq!(
            decode_config_csv_bytes("id,姓名\n1,张三".as_bytes()),
            "id,姓名\n1,张三"
        );
        assert_eq!(
            decode_config_csv_bytes(&[b'i', b'd', b',', 0xd6, 0xd0]),
            "id,中"
        );
        #[cfg(windows)]
        assert_eq!(
            decode_config_csv_bytes(&[b'i', b'd', b',', 0x94, 0x39, 0xfc, 0x36]),
            "id,😀"
        );
        assert_eq!(
            csv_cells("id,name\n1,\"A, B\"", CsvDialect::Groups).unwrap(),
            vec![vec!["id", "name"], vec!["1", "A, B"]]
        );
    }
    #[test]
    fn replay_filters_sequence_and_instance() {
        let mut t = Tracker::default();
        t.meeting = Some(Meeting {
            instance_id: "a".into(),
            meeting_number: "1".into(),
            topic: "".into(),
            meeting_type: 1,
            status: 3,
            status_name: "INMEETING".into(),
            started_at: 1,
            myself: None,
            is_host: false,
        });
        t.emit("users", json!({"n":1}));
        t.emit("users", json!({"n":2}));
        assert_eq!(
            t.history
                .iter()
                .filter(|e| e.seq > 1 && e.instance_id == "a")
                .count(),
            1
        );
        assert_eq!(t.history.iter().filter(|e| e.instance_id == "b").count(), 0);
    }
    #[test]
    fn jsonl_round_trip() {
        let x = LogEvent {
            seq: 1,
            at: 2,
            instance_id: "i".into(),
            kind: "hand".into(),
            payload: json!({"userId":8,"raised":true}),
        };
        let y: Value = serde_json::from_str(&x.wire().to_string()).unwrap();
        assert_eq!(y["seq"], 1);
        assert_eq!(y["raised"], true);
    }
    fn part(id: u32, name: &str, flags: u32) -> Participant {
        Participant {
            user_id: id,
            name: name.into(),
            flags: zoom_bridge::ParticipantFlags(flags),
            audio_type: 0,
        }
    }
    #[test]
    fn start_end_sequence() {
        let mut t = Tracker::default();
        let started = t.start("123".into(), "topic".into(), 1, 3, None).unwrap();
        assert_eq!(started["seq"], 1);
        let x = t.apply(
            Event::UserStatus {
                action: 2,
                error_code: 1,
                instance: 1,
                users: vec![part(2, "Guest", 0)],
                thread_id: 0,
            },
            None,
        );
        assert_eq!(x[0]["seq"], 2);
        let end = t.end("left").unwrap();
        assert_eq!(end["reason"], "left");
        assert_eq!(end["seq"], 3);
    }
    #[test]
    fn split_without_meeting_is_noop() {
        let mut t = Tracker::default();
        assert!(t.split().is_empty());
    }
    #[test]
    fn tracker_split_ends_with_manual_split_and_seeds_new_instance() {
        let mut t = Tracker::default();
        t.start("123".into(), "topic".into(), 1, 3, None);
        t.users = vec![User { user_id: 17, name: "Guest".into(), host: false, myself: false, waiting_room: false,
            audio_muted: false, video_on: false, audio_type: 0, raised_hand: false, talking: false, spotlighted: false }];
        let old = t.meeting.as_ref().unwrap().instance_id.clone();
        let out = t.split();
        assert_eq!(out[0]["kind"], "instance_ended");
        assert_eq!(out[0]["reason"], "manual_split");
        assert_eq!(out[1]["kind"], "instance_started");
        assert_ne!(out[1]["instanceId"], old);
        assert_eq!(out[2]["kind"], "users");
        assert_eq!(out[2]["action"], "sync_all");
        assert_eq!(out[2]["instanceId"], out[1]["instanceId"]);
        assert_eq!(out[2]["users"][0]["userId"], 17);
    }
    #[test]
    fn split_record_is_resumed_not_old() {
        let path = std::env::temp_dir().join(format!("zc-test-split-resume-{}", now()));
        let mut t = Tracker::new(Some(path.clone()));
        t.start("7".into(), "Topic".into(), 1, 3, None);
        let old_id = t.meeting.as_ref().unwrap().instance_id.clone();
        t.users = vec![User { user_id: 17, name: "Guest".into(), host: false, myself: false, waiting_room: false,
            audio_muted: false, video_on: false, audio_type: 0, raised_hand: false, talking: false, spotlighted: false }];
        let split = t.split();
        let new_id = split[1]["instanceId"].as_str().unwrap().to_owned();
        assert_ne!(old_id, new_id);
        drop(t);
        let mut resumed = Tracker::new(Some(path.clone()));
        let event = resumed.start("7".into(), "Topic".into(), 1, 3, None).unwrap();
        assert_eq!(event["kind"], "instance_resumed");
        assert_eq!(event["instanceId"], new_id);
        assert_ne!(event["instanceId"], old_id);
        let _ = fs::remove_dir_all(path);
    }
    #[test]
    fn split_snapshot_rebuilds_as_joined_before() {
        let mut t = Tracker::default();
        t.start("7".into(), "Topic".into(), 1, 3, None);
        t.users = vec![User { user_id: 17, name: "Guest".into(), host: false, myself: false, waiting_room: false,
            audio_muted: false, video_on: false, audio_type: 0, raised_hand: false, talking: false, spotlighted: false }];
        let split = t.split();
        let meeting = t.meeting.as_ref().unwrap();
        let events = split.iter().filter(|e| e["instanceId"] == meeting.instance_id).cloned().collect::<Vec<_>>();
        let record = EngineRecordProvider.try_build_record(
            &json!({"instanceId":meeting.instance_id,"meetingNumber":"7","topic":"Topic","startedAt":meeting.started_at}),
            &events, &json!({"roster":[],"aliases":[],"profiles":[]}), &json!({"mode":"generic"}), now()+1000,
        ).unwrap();
        let row = record["rows"].as_array().unwrap().iter().find(|r| r["zoomName"] == "Guest").unwrap();
        assert!(row["firstJoinAt"].is_string());
        assert_eq!(row["isCurrentlyPresent"], true);
    }
    #[test]
    fn waiting_admission_pair_and_rename() {
        let mut t = Tracker::default();
        t.start("1".into(), "".into(), 1, 3, None);
        let l = t.apply(
            Event::UserStatus {
                action: 3,
                error_code: 1,
                instance: 1,
                users: vec![part(8, "Guest", 1 << 8)],
                thread_id: 0,
            },
            None,
        );
        let a = t.apply(
            Event::UserStatus {
                action: 2,
                error_code: 1,
                instance: 1,
                users: vec![part(9, "Guest", 0)],
                thread_id: 0,
            },
            None,
        );
        assert_eq!(l[0]["action"], "left");
        assert_eq!(l[0]["users"][0]["waitingRoom"], true);
        assert_eq!(a[0]["users"][0]["userId"], 9);
        let r = t.apply(
            Event::UserStatus {
                action: 4,
                error_code: 1,
                instance: 1,
                users: vec![part(9, "Renamed", 0)],
                thread_id: 0,
            },
            None,
        );
        assert_eq!(r[0]["users"][0]["name"], "Renamed");
    }
    #[test]
    fn role_replies_emit_role_changed_once_and_host_flag_counts_as_host() {
        let mut t = Tracker::default();
        let me = User { user_id: 1, name: "me".into(), host: false, myself: true, waiting_room: false, audio_muted: false, video_on: false,
            audio_type: 0, raised_hand: false, talking: false, spotlighted: false };
        t.start("1".into(), "".into(), 1, 3, Some(me));
        let reply = |code: i32, value: i64| Event::AsyncResult { operation: "GetUserRoleByUserID".into(), code, value, thread_id: 0 };
        let roles = |out: &Vec<Value>| out.iter().filter(|v| v["kind"] == "role_changed").map(|v| v["role"].as_str().unwrap().to_owned()).collect::<Vec<_>>();
        assert_eq!(roles(&t.apply(reply(1, 2), None)), vec!["cohost"]);
        assert!(roles(&t.apply(reply(1, 2), None)).is_empty(), "identical reply must not emit again");
        assert!(roles(&t.apply(reply(0, 3), None)).is_empty(), "failed replies are ignored");
        assert_eq!(roles(&t.apply(reply(1, 3), None)), vec!["attendee"]);
        // The host flag alone (before any role reply) counts as host.
        let out = t.apply(Event::UserStatus { action: 4, error_code: 1, instance: 1, users: vec![part(1, "me", 5)], thread_id: 0 }, None);
        assert_eq!(roles(&out), vec!["host"]);
    }
    #[test]
    fn host_transfer_emits_self_changed() {
        let mut t = Tracker::default();
        let me = User {
            user_id: 1,
            name: "me".into(),
            host: false,
            myself: true,
            waiting_room: false,
            audio_muted: false,
            video_on: false,
            audio_type: 0,
            raised_hand: false,
            talking: false,
            spotlighted: false,
        };
        t.start("1".into(), "".into(), 1, 3, Some(me));
        let out = t.apply(
            Event::UserStatus {
                action: 4,
                error_code: 1,
                instance: 1,
                users: vec![part(1, "me", 5)],
                thread_id: 0,
            },
            None,
        );
        assert!(out
            .iter()
            .any(|v| v["kind"] == "self_changed" && v["isHost"] == true));
    }
    #[test]
    fn meeting_change_closes_old_instance() {
        let mut t = Tracker::default();
        t.start("1".into(), "".into(), 1, 3, None);
        let out = t.apply(
            Event::MeetingStatus {
                code: 3,
                thread_id: 0,
            },
            Some(("2".into(), "".into(), 1, 3, None)),
        );
        assert!(out
            .iter()
            .any(|v| v["kind"] == "instance_ended" && v["reason"] == "meeting_changed"));
        assert!(out.iter().any(|v| v["kind"] == "instance_started"));
    }
    #[test]
    fn replay_since_and_mismatch() {
        let mut t = Tracker::default();
        t.start("1".into(), "".into(), 1, 3, None);
        t.emit("users", json!({"n":1}));
        t.emit("users", json!({"n":2}));
        let id = t.meeting.as_ref().unwrap().instance_id.clone();
        assert_eq!(replay(&t, Some(&id), Some(2)).len(), 1);
        assert_eq!(replay(&t, Some("old"), Some(99)).len(), 3);
    }
    #[test]
    fn resumes_same_id_and_sequence() {
        let path = std::env::temp_dir().join(format!("zc-test-{}", now()));
        let mut t = Tracker::new(Some(path.clone()));
        let first = t.start("7".into(), "".into(), 1, 3, None).unwrap();
        let id = first["instanceId"].as_str().unwrap().to_owned();
        t.emit("users", json!({"action":"add"}));
        drop(t);
        let mut r = Tracker::new(Some(path.clone()));
        let next = r.start("7".into(), "".into(), 1, 3, None).unwrap();
        assert_eq!(next["instanceId"], id);
        assert_eq!(next["seq"], 3);
        let _ = fs::remove_dir_all(path);
    }
    #[test]
    fn quiet_live_meeting_heartbeat_keeps_resume_point_fresh() {
        let path = std::env::temp_dir().join(format!("zc-test-touch-{}", now()));
        let mut t = Tracker::new(Some(path.clone()));
        t.start("7".into(), "".into(), 1, 3, None).unwrap();
        // Pretend the last write was long ago; a heartbeat must refresh lastSeenAt.
        t.last_touch = 0;
        let before = now();
        t.touch();
        let r: Resume =
            serde_json::from_slice(&fs::read(path.join("current.json")).unwrap()).unwrap();
        assert!(r.last_seen_at >= before);
        // Throttled: an immediate second touch does not rewrite.
        let stamp = t.last_touch;
        t.touch();
        assert_eq!(t.last_touch, stamp);
        let _ = fs::remove_dir_all(path);
    }
    #[test]
    fn config_writes_must_match_engine_schema() {
        // A string personId once got stored and then broke every meeting record (500).
        let bad = json!([{"personId":"example-1","canonicalName":"张三","pinyin":"zhangsan","group":"A","active":true}]);
        assert!(config_schema_error("roster", &bad)
            .unwrap()
            .contains("invalid roster data"));
        let good = json!([{"personId":1,"canonicalName":"张三","pinyin":"zhangsan","group":"A","active":true}]);
        assert!(config_schema_error("roster", &good).is_none());
        assert!(
            config_schema_error("aliases", &json!([{"zoomName":"小张","personId":"x"}])).is_some()
        );
        assert!(config_schema_error("settings", &json!({"anything":true})).is_none());
    }
    #[test]
    fn ended_instance_is_never_resumed() {
        let path = std::env::temp_dir().join(format!("zc-test-end-{}", now()));
        let mut t = Tracker::new(Some(path.clone()));
        let first = t.start("7".into(), "".into(), 1, 3, None).unwrap();
        let id = first["instanceId"].as_str().unwrap().to_owned();
        t.emit("users", json!({"action":"add"}));
        t.end("ended");
        drop(t);
        // Same meeting number restarts right away (e.g. host ended then restarted the PMI).
        std::thread::sleep(Duration::from_millis(5));
        let mut r = Tracker::new(Some(path.clone()));
        let next = r.start("7".into(), "".into(), 1, 3, None).unwrap();
        assert_eq!(next["kind"], "instance_started");
        assert_ne!(next["instanceId"], id);
        let _ = fs::remove_dir_all(path);
    }
    fn hand_user(id: u32, raised: bool) -> Participant {
        Participant {
            user_id: id,
            name: format!("U{id}"),
            flags: zoom_bridge::ParticipantFlags(if raised { 1 << 5 } else { 0 }),
            audio_type: 1,
        }
    }
    fn hand_tracker() -> Tracker {
        let mut t = Tracker::default();
        t.start("7".into(), "".into(), 1, 3, None).unwrap();
        t
    }
    fn status(action: i32, users: Vec<Participant>) -> Event {
        Event::UserStatus { action, error_code: 0, instance: 1, users, thread_id: 0 }
    }
    fn other(name: &str, code: i32, value: i64) -> Event {
        Event::Other { name: name.into(), code, value, instance: 1, thread_id: 0 }
    }
    fn hands_of(out: &[Value]) -> Vec<&Value> {
        out.iter().filter(|v| v["kind"] == "hand").collect()
    }
    #[test]
    fn tracker_left_with_hand_emits_lower_reason_left() {
        let mut t = hand_tracker();
        t.apply(status(2, vec![hand_user(5, true)]), None);
        let out = t.apply(status(3, vec![hand_user(5, true)]), None);
        let hands = hands_of(&out);
        assert_eq!(hands.len(), 1);
        assert_eq!(hands[0]["raised"], false);
        assert_eq!(hands[0]["reason"], "left");
        // The hand event follows the leave in the log.
        assert_eq!(out[0]["kind"], "users");
        // Leaving with the hand down gives no hand event.
        t.apply(status(2, vec![hand_user(6, false)]), None);
        assert!(hands_of(&t.apply(status(3, vec![hand_user(6, false)]), None)).is_empty());
    }
    #[test]
    fn tracker_emoji_feedback_never_emits_hand() {
        let mut t = hand_tracker();
        t.apply(status(2, vec![hand_user(5, false)]), None);
        for code in [1, 0, 2, 9] {
            assert!(hands_of(&t.apply(other("OnEmojiFeedbackReceived", code, 5), None)).is_empty());
        }
    }
    #[test]
    fn tracker_feedback_and_reaction_events() {
        let mut t = hand_tracker();
        let yes = t.apply(other("OnEmojiFeedbackReceived", 2, 5), None);
        assert_eq!(yes[0]["kind"], "feedback");
        assert_eq!(yes[0]["userId"], 5);
        assert_eq!(yes[0]["type"], "event");
        assert_eq!(yes[0]["code"], 2);
        assert!(t.apply(other("OnEmojiFeedbackReceived", 1, 5), None).is_empty());
        let reaction = t.apply(other("OnEmojiReactionReceived", 2, 5), None);
        assert_eq!(reaction[0]["kind"], "reaction");
        assert_eq!(reaction[0]["userId"], 5);
        assert_eq!(reaction[0]["type"], "event");
        assert_eq!(reaction[0]["code"], 2);
    }
    #[test]
    fn feedback_and_reactions_are_stored_and_logged() {
        let (app, root) = deletion_test_app("reactions");
        let log_dir = root.join("meetings");
        let events = {
            let mut t = app.tracker.lock().unwrap();
            t.root = Some(log_dir.clone());
            let mut out = t.start("7".into(), "Class".into(), 1, 3, None).into_iter().collect::<Vec<_>>();
            out.extend(t.apply(other("OnEmojiFeedbackReceived", 2, 5), None));
            out.extend(t.apply(other("OnEmojiReactionReceived", 3, 5), None));
            out
        };
        let id = events[0]["instanceId"].as_str().unwrap().to_owned();
        publish(&app, events);
        let stored: Vec<(String, Value)> = app.store.events(&id).unwrap().into_iter().map(|e| (e.kind, e.payload)).collect();
        let find = |kind: &str| stored.iter().find(|(k, _)| k == kind).map(|(_, p)| p.clone()).unwrap_or_else(|| panic!("{kind} not stored: {stored:?}"));
        assert_eq!(find("feedback")["code"], 2);
        assert_eq!(find("reaction")["code"], 3);
        // The meeting log keeps them too, so a rebuilt database still has them.
        let log = fs::read_to_string(log_dir.join(format!("{id}.jsonl"))).unwrap();
        assert!(log.lines().any(|l| l.contains("\"kind\":\"feedback\"") && l.contains("\"type\":\"event\"") && l.contains("\"code\":2")), "{log}");
        let _ = fs::remove_dir_all(root);
    }
    #[test]
    fn tracker_hand_flag_refresh_emits_only_changes() {
        let mut t = hand_tracker();
        t.apply(status(2, vec![hand_user(5, true), hand_user(6, false)]), None);
        assert!(t.hand_flag_refresh(vec![hand_user(5, true), hand_user(6, false)].iter().map(user).collect()).is_empty());
        let out = t.hand_flag_refresh(vec![hand_user(5, false), hand_user(6, false)].iter().map(user).collect());
        assert_eq!(out.len(), 1);
        assert_eq!(out[0]["action"], "update");
        assert_eq!(out[0]["users"].as_array().unwrap().len(), 1);
        assert_eq!(out[0]["users"][0]["userId"], 5);
        assert!(t.hand_flag_refresh(vec![hand_user(5, false)].iter().map(user).collect()).is_empty());
    }
    /// Replays the 2026-11-23 host lab run (raise, lower-all, leave with hand up, feedback)
    /// through the tracker and the engine adapter, with and without the synthetic
    /// leave lowers (old logs lack them).
    #[test]
    fn hand_old_log_rebuilt_from_host_lab() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../docs/live-tests/2026-11-23/host-lab.jsonl");
        let text = fs::read_to_string(path).unwrap();
        let mut t = hand_tracker();
        let mut log = vec![];
        for line in text.lines() {
            let Ok(v) = serde_json::from_str::<Value>(line) else { continue };
            let p = &v["payload"];
            let e = match p["event"].as_str() {
                Some("user_status") => status(
                    p["action"].as_i64().unwrap_or(0) as i32,
                    p["users"].as_array().into_iter().flatten().map(|u| Participant {
                        user_id: u["user_id"].as_u64().unwrap_or(0) as u32,
                        name: u["name"].as_str().unwrap_or("").into(),
                        flags: zoom_bridge::ParticipantFlags(u["flags"].as_u64().unwrap_or(0) as u32),
                        audio_type: u["audio_type"].as_i64().unwrap_or(0) as i32,
                    }).collect(),
                ),
                Some("other") => other(
                    p["name"].as_str().unwrap_or(""),
                    p["code"].as_i64().unwrap_or(0) as i32,
                    p["value"].as_i64().unwrap_or(0),
                ),
                _ => continue,
            };
            log.extend(t.apply(e, None));
        }
        let left_lowers = log.iter().filter(|v| v["kind"] == "hand" && v["reason"] == "left").count();
        assert_eq!(left_lowers, 4, "host lab: 4 leaves with a hand up (docs/live-tests/2026-11-23)");
        let old_log: Vec<Value> = log.iter().filter(|v| v["reason"] != "left").cloned().collect();
        for events in [&log, &old_log] {
            let adapted = attend_engine::adapt_bridge_events(events).unwrap();
            let hands: Vec<&Value> = adapted.iter().filter(|e| e["eventType"] == "hand").collect();
            assert_eq!(
                hands.iter().filter(|h| h["reason"] == "left").count(),
                left_lowers,
                "every leave with a hand up is closed exactly once"
            );
            let mut last = std::collections::HashMap::<String, bool>::new();
            for h in &hands {
                let id = h["participantUUID"].as_str().unwrap().to_owned();
                let raised = h["raised"].as_bool().unwrap();
                assert_ne!(last.insert(id.clone(), raised), Some(raised), "repeated transition for {id}");
            }
            assert!(last.values().all(|raised| !raised), "no hand left open at the end of the lab run");
        }
    }
    #[tokio::test]
    async fn rg1c_websocket_subscribe_reconciles_config_commits_missed_by_the_client() {
        use tokio_tungstenite::{
            connect_async,
            tungstenite::{client::IntoClientRequest, Error, Message as ClientMessage},
            WebSocketStream,
        };
        use tower::ServiceExt;

        type ClientSocket =
            WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;
        async fn next_json(socket: &mut ClientSocket) -> Value {
            let message = tokio::time::timeout(Duration::from_secs(2), socket.next())
                .await
                .expect("bridge frame")
                .unwrap()
                .unwrap()
                .into_text()
                .unwrap();
            serde_json::from_str(&message).unwrap()
        }
        async fn subscribe(socket: &mut ClientSocket, since: u64) {
            let request = json!({"type":"subscribe","instanceId":"a","sinceSeq":since});
            socket
                .send(ClientMessage::Text(request.to_string()))
                .await
                .unwrap();
            assert_eq!(next_json(socket).await["type"], "state");
            assert_eq!(next_json(socket).await["type"], "zoom_status");
        }

        let (mut app, _) = deletion_test_app("rg1c-config-subscribe");
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
            .await
            .unwrap();
        app.port = listener.local_addr().unwrap().port();
        let replayed = {
            let mut tracker = app.tracker.lock().unwrap();
            tracker.meeting = Some(Meeting {
                instance_id: "a".into(),
                meeting_number: "1".into(),
                topic: "Test".into(),
                meeting_type: 1,
                status: 3,
                status_name: "INMEETING".into(),
                started_at: 1,
                myself: None,
                is_host: false,
            });
            tracker.emit("users", json!({})).unwrap()
        };
        let api = config_routes()
            .route("/bridge", get(ws))
            .layer(axum::middleware::from_fn_with_state(
                app.clone(),
                host_guard,
            ))
            .with_state(app.clone());
        let server = api.clone();
        let task = tokio::spawn(async move { axum::serve(listener, server).await.unwrap() });
        let groups = "/api/config/groups";
        let (status, initial) = call_json(&api, "GET", groups, Value::Null).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(app.tx.receiver_count(), 0);
        let put = |revision: &Value, name: &str| json!({"revision":revision,"value":[{"code":"A","name":name}]});
        let (status, first) = call_json(
            &api,
            "PUT",
            groups,
            put(&initial["revision"], "Before subscribe"),
        )
        .await;
        assert_eq!(status, StatusCode::OK);

        let request = |origin: &str| {
            let mut request = format!("ws://127.0.0.1:{}/bridge", app.port)
                .into_client_request()
                .unwrap();
            request
                .headers_mut()
                .insert("origin", origin.parse().unwrap());
            request
        };
        assert!(matches!(
            connect_async(request("https://example.test")).await,
            Err(Error::Http(response)) if response.status() == StatusCode::FORBIDDEN
        ));
        let origin = format!("http://localhost:{}", app.port);
        let (mut socket, _) = connect_async(request(&origin)).await.unwrap();
        assert_eq!(next_json(&mut socket).await["type"], "hello");
        subscribe(&mut socket, 0).await;
        assert_eq!(next_json(&mut socket).await, replayed);
        let changed = json!({"type":"config_changed"});
        assert_eq!(next_json(&mut socket).await, changed);
        assert_eq!(
            call_json(&api, "GET", groups, Value::Null).await,
            (StatusCode::OK, first.clone())
        );

        subscribe(&mut socket, 1).await;
        assert_eq!(next_json(&mut socket).await, changed);
        let denied = axum::http::Request::builder()
            .method("PUT")
            .uri(groups)
            .header("origin", "https://example.test")
            .header("content-type", "application/json")
            .body(axum::body::Body::from(
                put(&first["revision"], "Denied").to_string(),
            ))
            .unwrap();
        assert_eq!(
            api.clone().oneshot(denied).await.unwrap().status(),
            StatusCode::FORBIDDEN
        );
        assert!(
            tokio::time::timeout(Duration::from_millis(50), socket.next())
                .await
                .is_err()
        );

        let (status, second) =
            call_json(&api, "PUT", groups, put(&first["revision"], "Subscribed")).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(next_json(&mut socket).await, changed);
        drop(socket);
        let (status, third) = call_json(
            &api,
            "PUT",
            groups,
            put(&second["revision"], "Disconnected"),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let (mut socket, _) = connect_async(request(&origin)).await.unwrap();
        assert_eq!(next_json(&mut socket).await["type"], "hello");
        subscribe(&mut socket, 1).await;
        assert_eq!(next_json(&mut socket).await, changed);
        assert_eq!(
            call_json(&api, "GET", groups, Value::Null).await,
            (StatusCode::OK, third)
        );

        drop(socket);
        task.abort();
        assert!(task.await.unwrap_err().is_cancelled());
    }
    #[tokio::test]
    async fn websocket_streams_fake_source_event() {
        let (tx, _) = broadcast::channel(16);
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
            .await
            .unwrap();
        let addr = listener.local_addr().unwrap();
        let port = addr.port();
        let tracker = Arc::new(Mutex::new(Tracker::default()));
        let app = App {
            proof: Default::default(),
            tx: tx.clone(),
            tracker: tracker.clone(),
            session: Arc::new(Mutex::new(None)),
            shutdown: Arc::new(AtomicBool::new(false)),
            port,
            allowed: vec![],
            ui: None,
            log_dir: std::env::temp_dir(),
            store: Arc::new(
                Store::open(std::env::temp_dir().join(format!("zc-api-{}.db", now()))).unwrap(),
            ),
            provider: Arc::new(StubRecordProvider),
            record_updates: Arc::new(Mutex::new(std::collections::HashMap::new())),
            link: Default::default(),
        };
        let router = Router::new()
            .route("/bridge", get(ws))
            .fallback(get(root))
            .with_state(app);
        let task = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        use tokio_tungstenite::tungstenite::client::IntoClientRequest;
        let mut req = format!("ws://127.0.0.1:{port}/bridge")
            .into_client_request()
            .unwrap();
        req.headers_mut().insert(
            "origin",
            format!("http://localhost:{port}").parse().unwrap(),
        );
        let (mut ws, _) = tokio_tungstenite::connect_async(req).await.unwrap();
        assert!(ws
            .next()
            .await
            .unwrap()
            .unwrap()
            .into_text()
            .unwrap()
            .contains("hello"));
        ws.send(tokio_tungstenite::tungstenite::Message::Text(
            "{\"type\":\"subscribe\"}".into(),
        ))
        .await
        .unwrap();
        assert!(ws
            .next()
            .await
            .unwrap()
            .unwrap()
            .into_text()
            .unwrap()
            .contains("state"));
        // The subscribe snapshot also carries the current Zoom connection status.
        assert!(ws
            .next()
            .await
            .unwrap()
            .unwrap()
            .into_text()
            .unwrap()
            .contains("\"type\":\"zoom_status\""));
        assert_eq!(
            ws.next().await.unwrap().unwrap().into_text().unwrap(),
            r#"{"type":"config_changed"}"#
        );
        let (fake_tx, fake_rx) = mpsc::channel();
        fake_tx
            .send(Event::IpcStatus {
                code: status::IPC_STATUS_CONNECTED,
                message: "fake connected".into(),
                thread_id: 0,
            })
            .unwrap();
        let fake = FakeBridgeEventSource(fake_rx);
        let raw = fake.recv_event(Duration::from_millis(1)).unwrap();
        for event in tracker.lock().unwrap().apply(raw, None) {
            let _ = tx.send(event);
        }
        let pushed = tokio::time::timeout(Duration::from_secs(2), ws.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap()
            .into_text()
            .unwrap();
        assert!(pushed.contains("\"connected\":true"));
        task.abort();
    }
}
fn config_changed() -> Value {
    json!({"type":"config_changed"})
}
fn emit_config_changed(a: &App) {
    let _ = a.tx.send(config_changed());
}

async fn api_get_config(
    State(a): State<App>,
    axum::extract::Path(key): axum::extract::Path<String>,
    headers: HeaderMap,
) -> Response {
    if let Some(r) = api_origin(&a, &headers) {
        return r;
    }
    if !["roster", "aliases", "profiles", "settings", "groups"].contains(&key.as_str()) {
        return StatusCode::NOT_FOUND.into_response();
    }
    if key == "profiles" {
        if let Ok((revision, value)) = a.store.get_doc("profiles") {
            if !value
                .as_array()
                .is_some_and(|rows| rows.iter().any(|p| p["id"] == "default-all"))
            {
                let mut rows = value.as_array().cloned().unwrap_or_default();
                rows.push(json!({"id":"default-all","name":"All participants","description":"Factory default profile","includedSubgroups":[],"lateAfterMinutes":10,"returnWindowMinutes":8,"meetingIds":[],"topicKeywords":[],"groupSortOrder":[],"active":true,"isDefault":true}));
                if let Ok(Ok(next)) = a.store.put_doc("profiles", revision, &json!(rows), now()) {
                    emit_config_changed(&a);
                    return Json(json!({"revision":next,"value":rows})).into_response();
                }
            }
        }
    }
    match a.store.get_doc(&key) {
        Ok((revision, value)) => Json(json!({"revision":revision,"value":value})).into_response(),
        Err(e) => api_error(e),
    }
}
async fn api_put_config(
    State(a): State<App>,
    axum::extract::Path(key): axum::extract::Path<String>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    if let Some(r) = api_origin(&a, &headers) {
        return r;
    }
    if !["roster", "aliases", "profiles", "settings", "groups"].contains(&key.as_str()) {
        return StatusCode::NOT_FOUND.into_response();
    }
    let Some(rev) = body["revision"].as_u64() else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let val = body.get("value").cloned().unwrap_or(Value::Null);
    if key == "groups" {
        return save_groups(&a, rev, &val);
    }
    if let Some(message) = validate_config(&a, &key, &val) {
        return (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(json!({"error":"validation_error","message":message})),
        )
            .into_response();
    }
    if matches!(key.as_str(), "roster" | "profiles") {
        return save_group_references(&a, &key, rev, val);
    }
    match a.store.put_doc(&key, rev, &val, now()) {
        Ok(Ok(revision)) => Json(json!({"revision":revision,"value":val})).into_response(),
        Ok(Err(actual)) => Json(json!({"error":"stale_revision","revision":actual}))
            .into_response_with_status(StatusCode::CONFLICT),
        Err(e) => api_error(e),
    }
}
fn norm_config_name(value: &str) -> String {
    attend_engine::normalize_name(value)
}
async fn api_name_pinyin(_headers: HeaderMap, Json(body): Json<Value>) -> Response {
    let Some(name) = body["name"].as_str() else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    Json(json!({"pinyin":attend_engine::build_pinyin(name)})).into_response()
}
/// Every stored config document must deserialize into the attendance engine's types;
/// otherwise one malformed write (e.g. a string personId) breaks every record.
fn config_schema_error(key: &str, value: &Value) -> Option<String> {
    let result = match key {
        "roster" => {
            serde_json::from_value::<Vec<attend_engine::RosterPerson>>(value.clone()).map(|_| ())
        }
        "aliases" => {
            serde_json::from_value::<Vec<attend_engine::AliasMapping>>(value.clone()).map(|_| ())
        }
        "profiles" => {
            serde_json::from_value::<Vec<attend_engine::MeetingProfile>>(value.clone()).map(|_| ())
        }
        _ => Ok(()),
    };
    result.err().map(|e| format!("invalid {key} data: {e}"))
}
fn validate_config(a: &App, key: &str, value: &Value) -> Option<String> {
    if let Some(message) = config_schema_error(key, value) {
        return Some(message);
    }
    let rows = value.as_array()?;
    if key == "roster" {
        let mut names = std::collections::HashSet::new();
        let mut ids = std::collections::HashSet::new();
        for p in rows {
            let name = p["canonicalName"]
                .as_str()
                .or_else(|| p["name"].as_str())
                .unwrap_or("")
                .trim();
            if name.is_empty() {
                return Some("canonical name is required".into());
            }
            let normalized = norm_config_name(name);
            if !names.insert(normalized) {
                return Some(format!("duplicate canonical name: {name}"));
            }
            let id = p["personId"]
                .as_i64()
                .or_else(|| p["id"].as_i64())
                .unwrap_or(-1);
            if id < 0 || !ids.insert(id) {
                return Some(format!("invalid or duplicate roster id: {id}"));
            }
        }
        let aliases = a.store.get_doc("aliases").ok()?.1;
        for alias in aliases.as_array().into_iter().flatten() {
            let name = alias["zoomName"]
                .as_str()
                .or_else(|| alias["alias"].as_str())
                .unwrap_or("");
            if names.contains(&norm_config_name(name)) {
                return Some(format!("canonical name conflicts with nickname: {name}"));
            }
        }
    } else if key == "aliases" {
        let roster = a.store.get_doc("roster").ok()?.1;
        let roster_ids: std::collections::HashSet<i64> = roster
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|p| p["personId"].as_i64().or_else(|| p["id"].as_i64()))
            .collect();
        let canonical: std::collections::HashSet<String> = roster
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|p| p["canonicalName"].as_str().or_else(|| p["name"].as_str()))
            .map(norm_config_name)
            .collect();
        let mut seen = std::collections::HashSet::new();
        for alias in rows {
            let name = alias["zoomName"]
                .as_str()
                .or_else(|| alias["alias"].as_str())
                .unwrap_or("")
                .trim();
            let norm = norm_config_name(name);
            if norm.is_empty() || !seen.insert(norm.clone()) {
                return Some(format!("nickname is empty or duplicated: {name}"));
            }
            if canonical.contains(&norm) {
                return Some(format!("nickname conflicts with canonical name: {name}"));
            }
            let person_id = alias["personId"]
                .as_i64()
                .or_else(|| alias["id"].as_i64())
                .unwrap_or(-1);
            if !roster_ids.contains(&person_id) {
                return Some(format!("roster person not found: {person_id}"));
            }
        }
    } else if key == "profiles" {
        let current = a.store.get_doc("profiles").ok()?.1;
        let factory = current
            .as_array()
            .into_iter()
            .flatten()
            .find(|p| p["id"] == "default-all");
        if !rows.iter().any(|p| p["id"] == "default-all") {
            return Some("default-all profile is required".into());
        }
        if factory.is_some() && !rows.iter().any(|p| p["id"] == "default-all") {
            return Some("default-all profile is locked".into());
        }
        let mut ids = std::collections::HashSet::new();
        for p in rows {
            let id = p["id"].as_str().unwrap_or("");
            let name = p["name"].as_str().unwrap_or("").trim();
            if id.is_empty() || name.is_empty() {
                return Some("profile id and name are required".into());
            }
            if !ids.insert(id) {
                return Some(format!("duplicate profile id: {id}"));
            }
            if id == "default-all" {
                if let Some(old) = factory {
                    if old["name"] != p["name"] {
                        return Some("default-all name is locked".into());
                    }
                }
                if p["name"].as_str().is_some_and(|n| n.trim().is_empty()) {
                    return Some("default-all name is locked".into());
                }
            }
            for field in ["lateAfterMinutes", "returnWindowMinutes"] {
                if !p[field].as_u64().is_some_and(|n| n > 0) {
                    return Some(format!("{field} must be a positive integer"));
                }
            }
            for field in [
                "includedSubgroups",
                "meetingIds",
                "topicKeywords",
                "groupSortOrder",
            ] {
                if !p[field]
                    .as_array()
                    .is_some_and(|a| a.iter().all(Value::is_string))
                {
                    return Some(format!("{field} must be an array of strings"));
                }
            }
        }
    }
    None
}

async fn api_profiles_import_preview(
    State(a): State<App>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    if let Some(r) = api_origin(&a, &headers) {
        return r;
    }
    let Some(incoming) = body["profiles"].as_array().or_else(|| body.as_array()) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let [(revision, current), (_, groups)] = match a.store.get_docs(["profiles", "groups"]) {
        Ok(v) => v,
        Err(e) => return api_error(e),
    };
    let mut merged = current.as_array().cloned().unwrap_or_default();
    let mut changes = Vec::new();
    for (idx, raw) in incoming.iter().enumerate() {
        if raw["id"].as_str().unwrap_or("").is_empty()
            || raw["name"].as_str().unwrap_or("").trim().is_empty()
        {
            changes.push(json!({"row":idx+1,"action":"reject","reason":"id and name required"}));
            continue;
        }
        let mut p = raw.clone();
        if let Some(o) = p.as_object_mut() {
            o.remove("specialParticipants");
            o.remove("blacklist");
            for (key, default) in [
                ("description", json!("")),
                ("includedSubgroups", json!([])),
                ("lateAfterMinutes", json!(10)),
                ("returnWindowMinutes", json!(8)),
                ("meetingIds", json!([])),
                ("topicKeywords", json!([])),
                ("groupSortOrder", json!([])),
                ("active", json!(true)),
            ] {
                o.entry(key).or_insert(default);
            }
        }
        let id = p["id"].as_str().unwrap();
        let pos = merged.iter().position(|x| x["id"] == id);
        match pos {
            Some(i) => {
                if id == "default-all" && merged[i]["name"] != p["name"] {
                    changes.push(json!({"row":idx+1,"id":id,"action":"reject","reason":"default-all name is locked"}));
                } else {
                    changes.push(json!({"row":idx+1,"id":id,"action":"update"}));
                    let existing = merged[i].as_object_mut().expect("stored profile is an object");
                    existing.extend(p.as_object().expect("incoming profile is an object").clone());
                }
            }
            None => {
                changes.push(json!({"row":idx+1,"id":id,"action":"add"}));
                merged.push(p)
            }
        }
    }
    if let Some(msg) = validate_config(&a, "profiles", &json!(merged)) {
        return (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(json!({"message":msg})),
        )
            .into_response();
    }
    let groups = match read_groups(&groups) {
        Ok(groups) => groups,
        Err(error) => return api_error(error),
    };
    let mut value = json!(merged);
    if let Err(message) = normalize_references(
        "profiles", &mut value, &current, &mut GroupCodes::new(&groups),
    ) {
        return preset_validation_error(message);
    }
    Json(json!({"revision":revision,"value":value,"changes":changes})).into_response()
}
async fn api_profiles_import_commit(
    State(a): State<App>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    if let Some(r) = api_origin(&a, &headers) {
        return r;
    }
    let (Some(rev), Some(value)) = (body["revision"].as_u64(), body.get("value")) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    if let Some(msg) = validate_config(&a, "profiles", value) {
        return (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(json!({"message":msg})),
        )
            .into_response();
    }
    save_group_references(&a, "profiles", rev, value.clone())
}
async fn api_example_data_commit(
    State(a): State<App>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    if let Some(r) = api_origin(&a, &headers) {
        return r;
    }
    let [(rr, old_roster), (ar, old_aliases), (pr, old_profiles), (gr, old_groups)] =
        match a.store.get_docs(["roster", "aliases", "profiles", "groups"]) {
        Ok(docs) => docs,
        Err(e) => return api_error(e),
    };
    let (Some(new_roster), Some(new_aliases), Some(new_profiles)) = (
        body["roster"].as_array(),
        body["aliases"].as_array(),
        body["profiles"].as_array(),
    ) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let mut groups = match read_groups(&old_groups) {
        Ok(groups) => groups,
        Err(error) => return api_error(error),
    };
    let example_groups = match incoming_groups(&body) {
        Ok(groups) => groups,
        Err(error) => return preset_validation_error(error),
    };
    let mut codes = GroupCodes::new(&groups);
    for mut example in example_groups {
        if let Some(existing) = groups.iter_mut().find(|group| group.code.trim() == example.code.trim()) {
            existing.name = example.name;
        } else {
            if let Err(error) = validate_code(&example.code) {
                return preset_validation_error(error.into());
            }
            example.code = match codes.reference(&example.code) {
                Ok(code) => code,
                Err(message) => return (StatusCode::CONFLICT, Json(json!({"message":message}))).into_response(),
            };
            groups.push(example);
        }
    }
    let roster_names: std::collections::HashSet<String> = old_roster
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|p| p["canonicalName"].as_str())
        .map(norm_config_name)
        .collect();
    if let Some(p) = new_roster.iter().find(|p| {
        roster_names.contains(&norm_config_name(p["canonicalName"].as_str().unwrap_or("")))
    }) {
        return (StatusCode::CONFLICT,Json(json!({"message":format!("Example roster person {} conflicts with existing roster data",p["canonicalName"])}))).into_response();
    }
    let alias_names: std::collections::HashSet<String> = old_aliases
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|p| p["zoomName"].as_str())
        .map(norm_config_name)
        .collect();
    if let Some(p) = new_aliases
        .iter()
        .find(|p| alias_names.contains(&norm_config_name(p["zoomName"].as_str().unwrap_or(""))))
    {
        return (StatusCode::CONFLICT,Json(json!({"message":format!("Example alias {} conflicts with existing name matching",p["zoomName"])}))).into_response();
    }
    let new_canonical: std::collections::HashSet<String> = new_roster
        .iter()
        .filter_map(|p| p["canonicalName"].as_str())
        .map(norm_config_name)
        .collect();
    let old_canonical: std::collections::HashSet<String> = roster_names.clone();
    if let Some(p) = new_roster.iter().find(|p| {
        alias_names.contains(&norm_config_name(p["canonicalName"].as_str().unwrap_or("")))
    }) {
        return (StatusCode::CONFLICT,Json(json!({"message":format!("Example roster person {} conflicts with existing name matching",p["canonicalName"])}))).into_response();
    }
    if let Some(p) = new_aliases.iter().find(|p| {
        old_canonical.contains(&norm_config_name(p["zoomName"].as_str().unwrap_or("")))
            || new_canonical.contains(&norm_config_name(p["zoomName"].as_str().unwrap_or("")))
    }) {
        return (StatusCode::CONFLICT,Json(json!({"message":format!("Example alias {} conflicts with a canonical name",p["zoomName"])}))).into_response();
    }
    let profile_ids: std::collections::HashSet<String> = old_profiles
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|p| p["id"].as_str().map(str::to_owned))
        .collect();
    if let Some(p) = new_profiles
        .iter()
        .find(|p| profile_ids.contains(p["id"].as_str().unwrap_or("")))
    {
        return (
            StatusCode::CONFLICT,
            Json(json!({"message":format!("Example profile id {} already exists",p["id"])})),
        )
            .into_response();
    }
    let mut aliases = old_aliases.as_array().cloned().unwrap_or_default();
    aliases.extend(new_aliases.iter().cloned());
    let mut roster = old_roster.as_array().cloned().unwrap_or_default();
    roster.extend(new_roster.iter().cloned());
    let mut profiles = old_profiles.as_array().cloned().unwrap_or_default();
    for profile in new_profiles {
        let mut p = profile.clone();
        if let Some(o) = p.as_object_mut() {
            o.remove("specialParticipants");
            o.remove("blacklist");
        }
        profiles.push(p)
    }
    let (mut roster, aliases, mut profiles) = (json!(roster), json!(aliases), json!(profiles));
    for (key, val) in [("roster", &roster), ("aliases", &aliases), ("profiles", &profiles)] {
        if let Some(message) = config_schema_error(key, val) {
            return (
                StatusCode::UNPROCESSABLE_ENTITY,
                Json(json!({"message":message})),
            )
                .into_response();
        }
    }
    for (key, value, previous) in [
        ("roster", &mut roster, &old_roster),
        ("profiles", &mut profiles, &old_profiles),
    ] {
        if let Err(message) = normalize_references(key, value, previous, &mut codes) {
            return preset_validation_error(message);
        }
    }
    ensure_groups(&roster, &profiles, &mut groups);
    let docs = vec![
        ("roster".into(), rr, roster),
        ("aliases".into(), ar, aliases),
        ("profiles".into(), pr, profiles),
        ("groups".into(), gr, json!(groups)),
    ];
    match a.store.put_docs_atomic(&docs, now()) {
        Ok(Ok(_)) => {
            emit_config_changed(&a);
            Json(json!({"added":{"roster":new_roster.len(),"aliases":new_aliases.len(),"profiles":new_profiles.len()}})).into_response()
        }
        Ok(Err((key, _))) => (
            StatusCode::CONFLICT,
            Json(json!({"message":format!("{key} changed during example import; retry")})),
        )
            .into_response(),
        Err(e) => api_error(e),
    }
}

// Configuration CSV workflows are kept in the companion so preview and commit
// use the same normalization and validation as all other roster mutations.
enum CsvDialect {
    Groups,
    Roster,
    Aliases,
}

fn roster_csv_separator(input: &str) -> char {
    let mut quoted = false;
    let mut separator = ',';
    for ch in input.chars() {
        match ch {
            // The two quotes in an escaped pair leave the quote state unchanged.
            '"' => quoted = !quoted,
            ',' if !quoted => return ',',
            '，' if !quoted => separator = '，',
            '\n' if !quoted => break,
            _ => {}
        }
    }
    separator
}

fn csv_cells(input: &str, dialect: CsvDialect) -> Result<Vec<Vec<String>>, &'static str> {
    let separator = match dialect {
        CsvDialect::Roster => roster_csv_separator(input),
        _ => ',',
    };
    let strict_quotes = matches!(dialect, CsvDialect::Groups);
    let is_separator =
        |ch| ch == separator || (matches!(dialect, CsvDialect::Aliases) && ch == '，');
    let mut rows = Vec::new();
    let mut row = Vec::new();
    let mut cell = String::new();
    let mut quoted = false;
    let mut closed = false;
    let mut chars = input.chars().peekable();
    while let Some(ch) = chars.next() {
        if closed && strict_quotes && !is_separator(ch) && !matches!(ch, '\n' | '\r') {
            return Err("unexpected character after a quoted CSV cell");
        }
        match ch {
            '"' if quoted && chars.peek() == Some(&'"') => {
                cell.push('"');
                chars.next();
            }
            '"' if quoted => {
                quoted = false;
                closed = true;
            }
            '"' if cell.is_empty() || !strict_quotes => quoted = true,
            '"' => return Err("unexpected quote in an unquoted CSV cell"),
            ch if !quoted && is_separator(ch) => {
                row.push(std::mem::take(&mut cell));
                closed = false;
            }
            '\n' if !quoted => {
                row.push(std::mem::take(&mut cell));
                rows.push(std::mem::take(&mut row));
                closed = false;
            }
            '\r' if !quoted => {}
            _ => cell.push(ch),
        }
    }
    if quoted && strict_quotes {
        return Err("unterminated quoted CSV cell");
    }
    if !cell.is_empty() || !row.is_empty() || closed {
        row.push(cell);
        rows.push(row);
    }
    Ok(rows)
}
fn decode_config_csv_bytes(data: &[u8]) -> String {
    let bytes = data;
    let bytes = bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(bytes);
    std::str::from_utf8(bytes)
        .map(str::to_owned)
        .unwrap_or_else(|_| {
            #[cfg(windows)]
            {
                use windows_sys::Win32::Globalization::MultiByteToWideChar;
                const CP_GB18030: u32 = 54936;
                unsafe {
                    let size = MultiByteToWideChar(
                        CP_GB18030,
                        0,
                        bytes.as_ptr(),
                        bytes.len() as i32,
                        std::ptr::null_mut(),
                        0,
                    );
                    if size > 0 {
                        let mut wide = vec![0u16; size as usize];
                        let written = MultiByteToWideChar(
                            CP_GB18030,
                            0,
                            bytes.as_ptr(),
                            bytes.len() as i32,
                            wide.as_mut_ptr(),
                            size,
                        );
                        if written > 0 {
                            return String::from_utf16_lossy(&wide[..written as usize]);
                        }
                    }
                }
            }
            let (s, _, _) = encoding_rs::GBK.decode(bytes);
            s.into_owned()
        })
}
fn config_csv(body: &Value) -> Result<String, &'static str> {
    match (body.get("csv"), body.get("csvBytes")) {
        (Some(Value::String(csv)), None) => Ok(csv.trim_start_matches('\u{feff}').to_owned()),
        (None, Some(bytes)) => serde_json::from_value::<Vec<u8>>(bytes.clone())
            .map(|bytes| decode_config_csv_bytes(&bytes))
            .map_err(|_| "csvBytes must be an array of byte values"),
        _ => Err("supply csv or csvBytes"),
    }
}
fn csv_escape(s: &str, quote_fullwidth_comma: bool) -> String {
    if s.contains([',', '"', '\n', '\r']) || (quote_fullwidth_comma && s.contains('，')) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.into()
    }
}
fn decode_query_component(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(hex) = u8::from_str_radix(&value[i + 1..i + 3], 16) {
                out.push(hex);
                i += 3;
                continue;
            }
        }
        out.push(if bytes[i] == b'+' { b' ' } else { bytes[i] });
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}
fn bool_csv(v: &Value) -> &'static str {
    if v == false {
        "false"
    } else {
        "true"
    }
}
fn config_export_csv(a: &App, key: &str, zh: bool, selected: &[String]) -> Result<String, String> {
    let (rows, ungrouped) = if key == "roster" {
        let [(_, roster), (_, groups)] = a
            .store
            .get_docs(["roster", "groups"])
            .map_err(|e| e.to_string())?;
        let localized = if zh { "未分组" } else { "Ungrouped" };
        let collision = read_groups(&groups)?
            .iter()
            .any(|group| group.code.trim() == localized);
        (roster, if collision { UNGROUPED } else { localized })
    } else {
        (a.store.get_doc(key).map_err(|e| e.to_string())?.1, "")
    };
    if key == "groups" {
        let groups = read_groups(&rows)?;
        let mut out = String::from(if zh { "\u{feff}分组代码,分组名称\r\n" } else { "\u{feff}code,name\r\n" });
        for group in groups {
            out.push_str(&format!(
                "{},{}\r\n",
                csv_escape(&group.code, false),
                csv_escape(&group.name, false)
            ));
        }
        return Ok(out);
    }
    let fields: &[&str] = if key == "roster" {
        if zh {
            &["id", "姓名", "拼音", "分组", "启用", "删除"]
        } else {
            &["id", "canonicalName", "pinyin", "group", "active", "delete"]
        }
    } else if zh {
        &["固定编号", "姓名", "昵称", "删除", "最后使用时间"]
    } else {
        &[
            "personId",
            "canonicalName",
            "nickname",
            "delete",
            "lastUsedAt",
        ]
    };
    let mut out = String::from("\u{feff}");
    out.push_str(&fields.join(","));
    out.push_str("\r\n");
    let roster = if key == "aliases" {
        a.store.get_doc("roster").map_err(|e| e.to_string())?.1
    } else {
        Value::Null
    };
    for item in rows.as_array().into_iter().flatten() {
        let id = item["personId"]
            .as_i64()
            .or_else(|| item["id"].as_i64())
            .unwrap_or(0);
        let row_key = if key == "roster" {
            id.to_string()
        } else {
            item["id"]
                .as_i64()
                .map(|x| x.to_string())
                .unwrap_or_else(|| {
                    item["zoomName"]
                        .as_str()
                        .or_else(|| item["alias"].as_str())
                        .unwrap_or("")
                        .to_string()
                })
        };
        if !selected.is_empty() && !selected.contains(&row_key) {
            continue;
        }
        let values = if key == "roster" {
            vec![
                id.to_string(),
                item["canonicalName"].as_str().unwrap_or("").into(),
                item["pinyin"].as_str().unwrap_or("").into(),
                item["group"]
                    .as_str()
                    .filter(|code| group_identity(code).is_some())
                    .unwrap_or(ungrouped)
                    .into(),
                bool_csv(&item["active"]).into(),
                String::new(),
            ]
        } else {
            let pid = item["personId"].as_i64().unwrap_or(0);
            let cname = roster
                .as_array()
                .into_iter()
                .flatten()
                .find(|p| p["personId"].as_i64().or_else(|| p["id"].as_i64()) == Some(pid))
                .and_then(|p| p["canonicalName"].as_str())
                .unwrap_or("");
            vec![
                pid.to_string(),
                cname.into(),
                item["zoomName"]
                    .as_str()
                    .or_else(|| item["alias"].as_str())
                    .unwrap_or("")
                    .into(),
                String::new(),
                item["lastUsedAt"].as_str().unwrap_or("").into(),
            ]
        };
        out.push_str(
            &values
                .iter()
                .map(|v| csv_escape(v, key == "roster"))
                .collect::<Vec<_>>()
                .join(","),
        );
        out.push_str("\r\n");
    }
    Ok(out)
}
async fn api_config_export(
    State(a): State<App>,
    axum::extract::Path(key): axum::extract::Path<String>,
    headers: HeaderMap,
    uri: Uri,
) -> Response {
    if let Some(r) = api_origin(&a, &headers) {
        return r;
    }
    if !["roster", "aliases", "groups"].contains(&key.as_str()) {
        return StatusCode::NOT_FOUND.into_response();
    }
    let query = uri.query().unwrap_or("");
    let requested_language = query.split('&').find_map(|part| part.strip_prefix("language="));
    let zh = requested_language.map_or_else(
        || key == "groups" && a.store.get_doc("settings").is_ok_and(|(_, settings)| {
            settings["exportLanguage"].as_str().is_some_and(|language| language.starts_with("zh"))
        }),
        |language| language.starts_with("zh"),
    );
    let selected_query = uri
        .query()
        .unwrap_or("")
        .split("selected=")
        .nth(1)
        .unwrap_or("")
        .split('&')
        .next()
        .unwrap_or("");
    let selected = decode_query_component(selected_query)
        .split('|')
        .filter(|v| !v.is_empty())
        .map(str::to_owned)
        .collect::<Vec<String>>();
    let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S");
    let language = if zh { "zh" } else { "en" };
    let stem = match key.as_str() {
        "roster" | "groups" => format!("{key}-{language}-{stamp}"),
        _ => format!("zoom-name-matching-{language}-{stamp}"),
    };
    let filename = if selected.is_empty() {
        format!("{stem}.csv")
    } else {
        format!("{}-selected.csv", stem)
    };
    match config_export_csv(&a, &key, zh, &selected) {
        Ok(csv) => {
            let mut h = HeaderMap::new();
            h.insert(
                axum::http::header::CONTENT_TYPE,
                "text/csv; charset=utf-8".parse().unwrap(),
            );
            h.insert(
                axum::http::header::CONTENT_DISPOSITION,
                format!("attachment; filename=\"{filename}\"")
                    .parse()
                    .unwrap(),
            );
            (h, csv).into_response()
        }
        Err(e) => api_error(e),
    }
}
async fn api_config_import_preview(
    State(a): State<App>,
    axum::extract::Path(key): axum::extract::Path<String>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    if let Some(r) = api_origin(&a, &headers) {
        return r;
    }
    if key == "groups" {
        return group_csv_preview(&a.store, &body);
    }
    let dialect = match key.as_str() {
        "roster" => CsvDialect::Roster,
        "aliases" => CsvDialect::Aliases,
        _ => return StatusCode::NOT_FOUND.into_response(),
    };
    let is_roster = matches!(dialect, CsvDialect::Roster);
    let parsed = match config_csv(&body).and_then(|csv| csv_cells(&csv, dialect)) {
        Ok(parsed) => parsed,
        Err(message) => return Json(json!({"error":"validation_error","message":message}))
            .into_response_with_status(StatusCode::BAD_REQUEST),
    };
    if parsed.is_empty() {
        return Json(json!({"revision":0,"changes":[]})).into_response();
    }
    let norm_header = |s: &str| s.trim().to_lowercase().replace(char::is_whitespace, "");
    let headers: Vec<String> = parsed[0].iter().map(|x| norm_header(x)).collect();
    let [existing, (_, groups)] = match a.store.get_docs([key.as_str(), "groups"]) {
        Ok(docs) => docs,
        Err(e) => return api_error(e),
    };
    let groups = match read_groups(&groups) {
        Ok(groups) => groups,
        Err(error) => return api_error(error),
    };
    let mut group_codes = GroupCodes::new(&groups);
    let roster = if key == "aliases" {
        a.store.get_doc("roster").map(|x| x.1).unwrap_or(json!([]))
    } else {
        existing.1.clone()
    };
    let mut next = existing.1.as_array().cloned().unwrap_or_default();
    let mut changes = Vec::new();
    let mut import_alias_names = std::collections::HashSet::new();
    let mut next_id = next
        .iter()
        .filter_map(|x| x["personId"].as_i64().or_else(|| x["id"].as_i64()))
        .max()
        .unwrap_or(0)
        + 1;
    for (i, cells) in parsed.iter().enumerate().skip(1) {
        let has_extra_cells = is_roster && cells.len() > headers.len();
        if !has_extra_cells && cells.iter().all(|x| x.trim().is_empty()) {
            continue;
        }
        let raw = |names: &[&str]| -> &str {
            headers
                .iter()
                .position(|h| names.contains(&h.as_str()))
                .and_then(|idx| cells.get(idx))
                .map(String::as_str)
                .unwrap_or_default()
        };
        let get = |names: &[&str]| -> String { raw(names).trim().into() };
        let mut action = "Reject";
        let mut note = String::new();
        let mut before = Value::Null;
        let mut after = Value::Null;
        let mut pid = 0i64;
        if is_roster {
            let idtxt = get(&["id"]);
            let name = get(&["canonicalname/姓名", "canonicalname", "姓名"]);
            let delete = get(&["delete/删除", "delete", "删除"]);
            let id = idtxt.parse::<i64>().ok();
            let existing_pos = id.and_then(|id| {
                next.iter()
                    .position(|p| p["personId"].as_i64().or_else(|| p["id"].as_i64()) == Some(id))
            });
            let name = if name.is_empty() {
                existing_pos
                    .and_then(|p| next[p]["canonicalName"].as_str())
                    .unwrap_or("")
                    .to_string()
            } else {
                name
            };
            if has_extra_cells {
                pid = id.unwrap_or_default();
                before = existing_pos
                    .map(|pos| next[pos].clone())
                    .unwrap_or_default();
                note = format!(
                    "unexpected extra CSV cells (expected {}, found {})",
                    headers.len(),
                    cells.len()
                );
            } else if ["1", "true", "yes", "y", "是"].contains(&delete.to_lowercase().as_str()) {
                if let Some(id) = id {
                    if let Some(pos) = next.iter().position(|p| {
                        p["personId"].as_i64().or_else(|| p["id"].as_i64()) == Some(id)
                    }) {
                        before = next.remove(pos);
                        action = "Delete";
                        pid = id;
                    } else {
                        note = "roster person not found".into();
                    }
                } else {
                    note = "id is required for delete".into();
                }
            } else if name.is_empty() {
                note = "canonical name is required".into();
            } else if next.iter().enumerate().any(|(k, p)| {
                Some(k) != existing_pos
                    && norm_config_name(p["canonicalName"].as_str().unwrap_or(""))
                        == norm_config_name(&name)
            }) {
                // Same rule as the commit validation, so the preview never offers a failing save.
                note = format!("duplicate canonical name: {name}");
            } else {
                let pos = existing_pos;
                let pinyin = get(&["pinyin/拼音", "pinyin", "拼音"]);
                let raw_group = raw(&["group/分组", "group", "分组"]);
                let group = match group_codes.roster_csv_group(raw_group) {
                    Ok(group) => group,
                    Err(message) => {
                        changes.push(json!({"row":i+1,"action":"Reject","id":id.unwrap_or_default(),"before":pos.map(|p| &next[p]),"after":null,"notes":message,"aliasImpact":0}));
                        continue;
                    }
                };
                let active = get(&["active/启用", "active", "启用"]);
                let (obj, act) = if let Some(pos) = pos {
                    let mut o = next[pos].as_object().cloned().unwrap_or_default();
                    o.insert("canonicalName".into(), json!(name));
                    if !pinyin.is_empty() {
                        o.insert("pinyin".into(), json!(pinyin));
                    }
                    if let Some(group) = group {
                        o.insert("group".into(), json!(group));
                    }
                    if !active.is_empty() {
                        o.insert(
                            "active".into(),
                            json!(!["0", "false", "no", "n", "否", "停用"]
                                .contains(&active.to_lowercase().as_str())),
                        );
                    }
                    (o, "Update")
                } else {
                    let id = id.unwrap_or_else(|| {
                        let n = next_id;
                        next_id += 1;
                        n
                    });
                    let py = if pinyin.is_empty() {
                        attend_engine::build_pinyin(&name)
                    } else {
                        pinyin
                    };
                    let active_on = active.is_empty()
                        || !["0", "false", "no", "n", "否", "停用"]
                            .contains(&active.to_lowercase().as_str());
                    (
                        serde_json::Map::from_iter([
                            ("personId".into(), json!(id)),
                            ("canonicalName".into(), json!(name)),
                            ("pinyin".into(), json!(py)),
                            ("group".into(), json!(group.unwrap_or_default())),
                            ("active".into(), json!(active_on)),
                        ]),
                        "Add",
                    )
                };
                pid = obj.get("personId").and_then(Value::as_i64).unwrap_or(0);
                after = Value::Object(obj.clone());
                action = act;
                before = pos.map(|p| next[p].clone()).unwrap_or(Value::Null);
                if let Some(pos) = pos {
                    next[pos] = after.clone();
                } else {
                    next.push(after.clone());
                }
            }
        } else {
            let nick = get(&["nickname/昵称", "nickname", "昵称"]);
            let pidtxt = get(&["personid", "固定编号", "id"]);
            let canonical = get(&["canonicalname/姓名", "canonicalname", "姓名"]);
            let del = get(&["delete/删除", "delete", "删除"]);
            let id = pidtxt.parse::<i64>().ok();
            let keyname = attend_engine::normalize_name(&nick);
            let found = next.iter().position(|x| {
                x["zoomName"]
                    .as_str()
                    .or_else(|| x["alias"].as_str())
                    .is_some_and(|n| attend_engine::normalize_name(n) == keyname)
            });
            let delete = matches!(
                del.to_lowercase().as_str(),
                "1" | "true" | "yes" | "y" | "是"
            );
            if !del.is_empty()
                && !matches!(
                    del.to_lowercase().as_str(),
                    "1" | "true" | "yes" | "y" | "是" | "0" | "false" | "no" | "n" | "否"
                )
            {
                note = "invalid delete boolean".into();
            } else if nick.is_empty() {
                note = "nickname is required".into();
            } else if !import_alias_names.insert(keyname.clone()) {
                note = "nickname appears more than once in the import".into();
            } else if delete {
                if let Some(pos) = found {
                    before = next.remove(pos);
                    action = "Delete";
                    pid = before["personId"].as_i64().unwrap_or(0);
                } else {
                    note = "nickname not found".into();
                }
            } else {
                let resolved = id.or_else(|| {
                    roster
                        .as_array()
                        .into_iter()
                        .flatten()
                        .find(|p| {
                            p["canonicalName"].as_str().is_some_and(|n| {
                                attend_engine::normalize_name(n)
                                    == attend_engine::normalize_name(&canonical)
                            })
                        })
                        .and_then(|p| p["personId"].as_i64().or_else(|| p["id"].as_i64()))
                });
                let target =
                    resolved.and_then(|rid| {
                        roster.as_array().into_iter().flatten().find(|p| {
                            p["personId"].as_i64().or_else(|| p["id"].as_i64()) == Some(rid)
                        })
                    });
                if let Some(rid) = resolved.filter(|_| target.is_some()) {
                    let canonical_conflict = roster.as_array().into_iter().flatten().any(|p| {
                        p["canonicalName"]
                            .as_str()
                            .is_some_and(|n| attend_engine::normalize_name(n) == keyname)
                    });
                    if canonical_conflict {
                        note = "nickname conflicts with canonical name".into();
                    } else if let Some(person) = target {
                        if !canonical.is_empty()
                            && !person["canonicalName"].as_str().is_some_and(|n| {
                                attend_engine::normalize_name(n)
                                    == attend_engine::normalize_name(&canonical)
                            })
                        {
                            note = "ID and canonical name do not match".into();
                        } else {
                            pid = rid;
                            let last =
                                get(&["lastused/最后使用时间", "lastusedat", "最后使用时间"]);
                            if let Some(pos) = found {
                                before = next[pos].clone();
                                let oldlast = next[pos]["lastUsedAt"].clone();
                                after = json!({"zoomName":nick,"personId":pid,"notes":next[pos]["notes"].as_str().unwrap_or(""),"lastUsedAt":if last.is_empty(){oldlast}else{json!(last)}});
                                next[pos] = after.clone();
                                action = "Update";
                            } else {
                                after = json!({"zoomName":nick,"personId":pid,"notes":"","lastUsedAt":if last.is_empty(){Value::Null}else{json!(last)}});
                                next.push(after.clone());
                                action = "Add";
                            }
                        }
                    } else {
                        note = format!("roster person {rid} not found");
                    }
                } else {
                    note = "ID or canonical name must identify a roster person".into();
                }
            }
        }
        changes.push(json!({"row":i+1,"action":action,"id":pid,"before":before,"after":after,"notes":note,"aliasImpact":if key=="roster"&&action=="Delete" { a.store.get_doc("aliases").ok().and_then(|(_,v)|v.as_array().cloned()).unwrap_or_default().iter().filter(|x|x["personId"].as_i64()==Some(pid)).count() } else {0}}));
    }
    let result = json!({"revision":existing.0,"changes":changes,"value":next});
    Json(result).into_response()
}
async fn api_config_import_commit(
    State(a): State<App>,
    axum::extract::Path(key): axum::extract::Path<String>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    if let Some(r) = api_origin(&a, &headers) {
        return r;
    }
    if key == "groups" {
        return group_csv_commit(&a, &body);
    }
    if !["roster", "aliases"].contains(&key.as_str()) {
        return StatusCode::NOT_FOUND.into_response();
    }
    let Some(revision) = body["revision"].as_u64() else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let Some(value) = body.get("value") else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    // Like AttendFlow: rejected rows are skipped; the previewed `value` already
    // contains only the applicable rows, and it is validated below.
    if let Some(message) = validate_config(&a, &key, value) {
        return (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(json!({"error":"validation_error","message":message})),
        )
            .into_response();
    }
    if key == "roster" {
        return save_group_references(&a, &key, revision, value.clone());
    }
    match a.store.put_doc(&key, revision, value, now()) {
        Ok(Ok(revision)) => Json(json!({"revision":revision,"value":value})).into_response(),
        Ok(Err(actual)) => Json(json!({"error":"stale_revision","revision":actual}))
            .into_response_with_status(StatusCode::CONFLICT),
        Err(e) => api_error(e),
    }
}
async fn api_meetings(State(a): State<App>, headers: HeaderMap) -> Response {
    if let Some(r) = api_origin(&a, &headers) {
        return r;
    }
    match a.store.meeting_summaries() {
        Ok(mut rows) => {
            for row in &mut rows {
                let id = row["instanceId"].as_str().unwrap_or_default();
                if let Ok((_, state)) = a.store.get_state(id) {
                    if let Some(name) = state.get("customName").and_then(Value::as_str) {
                        row["customName"] = json!(name);
                    }
                }
            }
            Json(rows).into_response()
        }
        Err(e) => api_error(e),
    }
}
async fn api_new_record(State(a): State<App>, headers: HeaderMap) -> Response {
    if let Some(r) = api_origin(&a, &headers) { return r; }
    let mut tracker = a.tracker.lock().unwrap();
    if tracker.meeting.is_none() {
        return Json(json!({"error":"no_active_meeting"})).into_response_with_status(StatusCode::CONFLICT);
    }
    let events = tracker.split();
    let id = tracker.meeting.as_ref().map(|m| m.instance_id.clone());
    drop(tracker);
    publish(&a, events);
    match id {
        Some(instance_id) => Json(json!({"instanceId":instance_id})).into_response(),
        None => Json(json!({"error":"no_active_meeting"})).into_response_with_status(StatusCode::CONFLICT),
    }
}
async fn api_meeting(
    State(a): State<App>,
    axum::extract::Path(id): axum::extract::Path<String>,
    headers: HeaderMap,
) -> Response {
    if let Some(r) = api_origin(&a, &headers) {
        return r;
    }
    match a.store.meeting(&id) {
        Ok(Some(mut v)) => {
            if let Ok((_, state)) = a.store.get_state(&id) {
                if let Some(name) = state.get("customName").and_then(Value::as_str) {
                    v["customName"] = json!(name);
                }
            }
            Json(v).into_response()
        }
        Ok(None) => StatusCode::NOT_FOUND.into_response(),
        Err(e) => api_error(e),
    }
}
async fn api_events(
    State(a): State<App>,
    axum::extract::Path(id): axum::extract::Path<String>,
    headers: HeaderMap,
) -> Response {
    if let Some(r) = api_origin(&a, &headers) {
        return r;
    }
    match a.store.events(&id) {
        Ok(v) => Json(v.iter().map(|e| stored_event(&id, e)).collect::<Vec<_>>()).into_response(),
        Err(e) => api_error(e),
    }
}
async fn api_record(
    State(a): State<App>,
    axum::extract::Path(id): axum::extract::Path<String>,
    headers: HeaderMap,
) -> Response {
    if let Some(r) = api_origin(&a, &headers) {
        return r;
    }
    let Ok(Some(meeting)) = a.store.meeting(&id) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    if meeting["source"] == "imported" {
        return Json(meeting["importedRecord"].clone()).into_response();
    }
    let events = match a.store.events(&id) {
        Ok(e) => e,
        Err(e) => return api_error(e),
    };
    let vals = events
        .iter()
        .map(|e| {
            let mut v = stored_event(&id, e);
            v["instanceId"] = Value::Null;
            v
        })
        .collect::<Vec<_>>();
    let docs = match record_config(&a.store, true) {
        Ok(config) => config,
        Err(error) => return api_error(error),
    };
    let state = a
        .store
        .get_state(&id)
        .map(|x| x.1)
        .unwrap_or(json!({"mode":"generic"}));
    match a
        .provider
        .try_build_record(&meeting, &vals, &docs, &state, now())
    {
        Ok(mut record) => {
            // The UI reads the top-level `rows`; the nested copy doubled the payload.
            if let Some(nested) = record.get_mut("record").and_then(Value::as_object_mut) {
                nested.remove("rows");
            }
            Json(record).into_response()
        }
        Err(error) => {
            log::error!("record {id}: attendance engine failed: {error}");
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({"error":"engine_failed","message":error})),
            )
                .into_response()
        }
    }
}
async fn api_record_export(
    State(a): State<App>,
    axum::extract::Path(id): axum::extract::Path<String>,
    headers: HeaderMap,
    axum::extract::Query(query): axum::extract::Query<std::collections::HashMap<String, String>>,
) -> Response {
    if let Some(r) = api_origin(&a, &headers) {
        return r;
    }
    let kind = query.get("kind").map(String::as_str).unwrap_or("json");
    if !["json", "summary", "manual"].contains(&kind) {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let Some(meeting) = a.store.meeting(&id).ok().flatten() else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let events = match a.store.events(&id) {
        Ok(v) => v,
        Err(e) => return api_error(e),
    };
    let values = events
        .iter()
        .map(|e| stored_event(&id, e))
        .collect::<Vec<_>>();
    let config = match record_config(&a.store, false) {
        Ok(config) => config,
        Err(error) => return api_error(error),
    };
    let (revision, mut state) = match a.store.get_state(&id) {
        Ok(v) => v,
        Err(e) => return api_error(e),
    };
    if state["raiseHandEntries"].as_array().is_none() {
        state["raiseHandEntries"] = json!(crate::record_export::hand_entries(&values));
    }
    let record = if meeting["source"] == "imported" {
        meeting["importedRecord"].clone()
    } else {
        match a
            .provider
            .try_build_record(&meeting, &values, &config, &state, now())
        {
            Ok(v) => v,
            Err(e) => {
                return (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Json(json!({"message":e})),
                )
                    .into_response()
            }
        }
    };
    let exported_at = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    state["exportedAt"] = json!(exported_at);
    state["needsExport"] = json!(false);
    match a.store.put_state(&id, revision, &state, now()) {
        Ok(Ok(_)) => {}
        Ok(Err(actual)) => {
            return (
                StatusCode::CONFLICT,
                Json(json!({"error":"stale_revision","revision":actual})),
            )
                .into_response()
        }
        Err(e) => return api_error(e),
    }
    emit_record_updated(&a, &id);
    let language = query.get("language").map(String::as_str).unwrap_or("en");
    let Some(file) = crate::record_export::artifacts(
        &meeting,
        &record,
        &state,
        &values,
        &exported_at,
        language,
        kind,
    )
    .into_iter()
    .next() else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    let mut response = (
        StatusCode::OK,
        [
            (
                axum::http::header::CONTENT_TYPE,
                file.content_type.to_string(),
            ),
            (
                axum::http::header::CONTENT_DISPOSITION,
                format!("attachment; filename=\"{}\"", file.filename),
            ),
        ],
        file.bytes,
    )
        .into_response();
    response.headers_mut().insert(
        "x-exported-at",
        axum::http::HeaderValue::from_str(&exported_at).unwrap(),
    );
    response
}
fn normalize_imported_record(item: &Value, index: usize) -> Result<Value, String> {
    let session = item.get("session").unwrap_or(item);
    let is_session = item.get("session").is_some() || session.get("derivedRows").is_some();
    let source_meeting = if is_session {
        session
    } else {
        item.get("meeting").unwrap_or(item)
    };
    let id = source_meeting["instanceId"]
        .as_str()
        .or_else(|| source_meeting["sessionId"].as_str())
        .or_else(|| session["sessionId"].as_str())
        .unwrap_or("");
    let number = source_meeting["meetingNumber"]
        .as_str()
        .or_else(|| source_meeting["meetingId"].as_str())
        .or_else(|| session["metadata"]["meetingId"].as_str())
        .unwrap_or("");
    let topic = source_meeting["topic"]
        .as_str()
        .or_else(|| source_meeting["meetingTopic"].as_str())
        .or_else(|| session["metadata"]["meetingTopic"].as_str())
        .unwrap_or("Imported meeting");
    let started = parse_meeting_timestamp(&source_meeting["startedAt"]).unwrap_or_else(now);
    let mut record = if is_session {
        let mut record = json!({
            "rows": session["derivedRows"],
            "summary": session["summary"],
            "mode": session["mode"].as_str().filter(|mode| matches!(*mode, "generic" | "roster")).unwrap_or("roster"),
        });
        for key in ["movementEvents", "nameChangeEvents", "raiseHandEntries", "raiseHandCaptures"] {
            if session[key].is_array() {
                record[key] = session[key].clone();
            }
        }
        record
    } else {
        item["record"].clone()
    };
    if record.is_null() {
        return Err("record rows are missing".into());
    }
    if record["rows"].is_null() {
        if let Some(rows) = session["derivedRows"].as_array() {
            record["rows"] = json!(rows)
        } else {
            return Err("derived rows are missing".into());
        }
    }
    let instance_id = if id.is_empty() {
        format!("imported-{}-{index}", now())
    } else {
        format!("imported-{id}")
    };
    Ok(
        json!({"meeting":{"instanceId":instance_id,"meetingNumber":number,"topic":topic,"meetingType":0,"status":0,"statusName":"Imported","startedAt":started,"endedAt":parse_meeting_timestamp(&source_meeting["endedAt"]).or(Some(started)),"endReason":"imported","isHost":false,"source":"imported","importedRecord":record},"record":record,"source":"imported"}),
    )
}
fn parse_meeting_timestamp(value: &Value) -> Option<u64> {
    value
        .as_u64()
        .or_else(|| value.as_str().and_then(|s| s.parse().ok()))
        .or_else(|| {
            value
                .as_str()
                .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
                .map(|d| d.timestamp_millis().max(0) as u64)
        })
}
async fn api_records_import_preview(
    State(a): State<App>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    if let Some(r) = api_origin(&a, &headers) {
        return r;
    }
    let items = if let Some(v) = body.as_array() {
        v.clone()
    } else if let Some(v) = body["records"].as_array() {
        v.clone()
    } else if let Some(v) = body["sessions"].as_array() {
        v.clone()
    } else if body["version"].as_u64() == Some(3) && body["session"].is_object() {
        vec![body.clone()]
    } else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let active = a
        .tracker
        .lock()
        .unwrap()
        .meeting
        .as_ref()
        .map(|m| m.meeting_number.clone());
    let mut plans = Vec::new();
    for (i, item) in items.iter().enumerate() {
        match normalize_imported_record(item, i) {
            Ok(v) => {
                let number = v["meeting"]["meetingNumber"].as_str().unwrap_or("");
                let instance = v["meeting"]["instanceId"].as_str().unwrap_or("");
                let reject = active.as_deref() == Some(number);
                let update = a.store.meeting(instance).ok().flatten().is_some();
                plans.push(json!({"action":if reject{"reject"}else if update{"update"}else{"add"},"reason":if reject{"would overwrite live meeting"}else{""},"value":v}));
            }
            Err(e) => plans.push(json!({"action":"reject","reason":e})),
        }
    }
    Json(json!({"plans":plans})).into_response()
}
async fn api_records_import_commit(
    State(a): State<App>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    if let Some(r) = api_origin(&a, &headers) {
        return r;
    }
    let Some(plans) = body["plans"].as_array() else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    if plans.iter().any(|p| p["action"] == "reject") {
        return (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(json!({"message":"Import preview contains rejected records"})),
        )
            .into_response();
    }
    let active = a
        .tracker
        .lock()
        .unwrap()
        .meeting
        .as_ref()
        .map(|m| m.meeting_number.clone());
    if plans
        .iter()
        .any(|p| active.as_deref() == p["value"]["meeting"]["meetingNumber"].as_str())
    {
        return (
            StatusCode::CONFLICT,
            Json(json!({"message":"Cannot import over the live meeting"})),
        )
            .into_response();
    }
    let mut imported = 0;
    for p in plans {
        let m = &p["value"]["meeting"];
        if let Err(e) = a.store.upsert_meeting(
            m,
            Some((m["endedAt"].as_u64().unwrap_or_else(now), "imported".into())),
            0,
        ) {
            return api_error(e);
        }
        imported += 1;
    }
    Json(json!({"imported":imported})).into_response()
}
fn stored_event(id: &str, e: &attend_store::EventRow) -> Value {
    let mut v = json!({"seq":e.seq,"at":e.at,"instanceId":id,"kind":e.kind});
    if let (Some(dst), Some(src)) = (v.as_object_mut(), e.payload.as_object()) {
        dst.extend(src.clone())
    }
    v
}
async fn api_get_state(
    State(a): State<App>,
    axum::extract::Path(id): axum::extract::Path<String>,
    headers: HeaderMap,
) -> Response {
    if let Some(r) = api_origin(&a, &headers) {
        return r;
    }
    match a.store.get_state(&id) {
        Ok((revision, value)) => Json(json!({"revision":revision,"value":value})).into_response(),
        Err(e) => api_error(e),
    }
}
async fn api_put_state(
    State(a): State<App>,
    axum::extract::Path(id): axum::extract::Path<String>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    if let Some(r) = api_origin(&a, &headers) {
        return r;
    }
    let Some(rev) = body["revision"].as_u64() else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let mut val = body.get("value").cloned().unwrap_or(json!({}));
    if let Some(name) = val.get("customName").and_then(Value::as_str).map(str::trim) {
        if name.is_empty() { val.as_object_mut().map(|o| o.remove("customName")); }
        else { val["customName"] = json!(name.chars().take(100).collect::<String>()); }
    }
    match a.store.put_state(&id, rev, &val, now()) {
        Ok(Ok(revision)) => {
            emit_record_updated(&a, &id);
            Json(json!({"revision":revision,"value":val})).into_response()
        }
        Ok(Err(u64::MAX)) => StatusCode::NOT_FOUND.into_response(),
        Ok(Err(actual)) => Json(json!({"error":"stale_revision","revision":actual}))
            .into_response_with_status(StatusCode::CONFLICT),
        Err(e) => api_error(e),
    }
}
/// Session participant id without the legacy `participant:` / `guest:` row prefixes.
fn bare_participant_id(id: &str) -> &str {
    id.strip_prefix("participant:")
        .or_else(|| id.strip_prefix("guest:"))
        .unwrap_or(id)
}

async fn api_reconciliation_decision(
    State(a): State<App>,
    axum::extract::Path(id): axum::extract::Path<String>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    if let Some(r) = api_origin(&a, &headers) {
        return r;
    }
    let (Some(state_revision), Some(alias_revision), Some(mut state)) = (
        body["revision"].as_u64(),
        body["aliasesRevision"].as_u64(),
        body.get("value").cloned(),
    ) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let alias_result = a.store.get_doc("aliases");
    let (actual_alias_revision, aliases) = match alias_result {
        Ok(v) => v,
        Err(e) => return api_error(e),
    };
    if actual_alias_revision != alias_revision {
        return (
            StatusCode::CONFLICT,
            Json(
                json!({"error":"stale_revision","key":"aliases","revision":actual_alias_revision}),
            ),
        )
            .into_response();
    }
    let Some(rows) = aliases.as_array() else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    if state["reconciliationDecisions"].is_null() && state["decisions"].is_array() {
        state["reconciliationDecisions"] = state["decisions"].clone();
    }
    if state["reconciliationDecisions"].is_null() {
        state["reconciliationDecisions"] = json!([]);
    }
    let decisions = state["reconciliationDecisions"].as_array_mut().unwrap();
    if body["revertId"].is_string() {
        let revert_id = body["revertId"].as_str().unwrap();
        decisions.retain(|d| d["id"].as_str() != Some(revert_id));
    } else {
        let Some(decision) = body.get("decision") else {
            return StatusCode::BAD_REQUEST.into_response();
        };
        let parsed: attend_engine::ReconciliationDecision =
            match serde_json::from_value(decision.clone()) {
                Ok(v) => v,
                Err(e) => {
                    return (
                        StatusCode::UNPROCESSABLE_ENTITY,
                        Json(json!({"message":format!("Invalid decision: {e}")})),
                    )
                        .into_response()
                }
            };
        let zoom_name = if parsed.zoom_name_at_decision.is_empty() {
            &parsed.zoom_name
        } else {
            &parsed.zoom_name_at_decision
        };
        let norm = norm_config_name(zoom_name);
        let roster = a.store.get_doc("roster").map(|x| x.1).unwrap_or(json!([]));
        let mut next_aliases = rows.clone();
        match &parsed.action {
            attend_engine::DecisionAction::Match
            | attend_engine::DecisionAction::NameChangeKeepMatch => {
                let Some(person_id) = parsed.person_id else {
                    return (
                        StatusCode::UNPROCESSABLE_ENTITY,
                        Json(json!({"message":"A roster person is required for a match."})),
                    )
                        .into_response();
                };
                let Some(person) = roster
                    .as_array()
                    .into_iter()
                    .flatten()
                    .find(|p| p["personId"].as_u64() == Some(person_id))
                else {
                    return (
                        StatusCode::UNPROCESSABLE_ENTITY,
                        Json(json!({"message":"The selected roster person no longer exists."})),
                    )
                        .into_response();
                };
                let canonical = person["canonicalName"].as_str().unwrap_or("");
                if norm_config_name(canonical) == norm {
                    if parsed.action == attend_engine::DecisionAction::Match {
                        return (StatusCode::UNPROCESSABLE_ENTITY, Json(json!({"message":"A nickname must differ from the canonical name."}))).into_response();
                    }
                }
                if let Some(other) = roster.as_array().into_iter().flatten().find(|p| {
                    p["personId"].as_u64() != Some(person_id)
                        && norm_config_name(p["canonicalName"].as_str().unwrap_or("")) == norm
                }) {
                    return (StatusCode::UNPROCESSABLE_ENTITY, Json(json!({"message":format!("Nickname '{}' is already a canonical roster name.", other["canonicalName"].as_str().unwrap_or(zoom_name))}))).into_response();
                }
                if let Some(existing) = rows.iter().find(|a| {
                    norm_config_name(a["zoomName"].as_str().unwrap_or("")) == norm
                        && a["personId"].as_u64() != Some(person_id)
                }) {
                    return (StatusCode::UNPROCESSABLE_ENTITY, Json(json!({"message":format!("Nickname '{}' already belongs to another roster person.", existing["zoomName"].as_str().unwrap_or(zoom_name))}))).into_response();
                }
                next_aliases
                    .retain(|a| norm_config_name(a["zoomName"].as_str().unwrap_or("")) != norm);
                if norm_config_name(canonical) != norm {
                    next_aliases
                        .push(json!({"zoomName":zoom_name,"personId":person_id,"notes":""}));
                }
            }
            attend_engine::DecisionAction::Guest | attend_engine::DecisionAction::Split => {
                next_aliases
                    .retain(|a| norm_config_name(a["zoomName"].as_str().unwrap_or("")) != norm);
            }
            _ => {}
        }
        // Older builds saved unmatched rows as `participant:<id>` / `guest:<id>`; replace those
        // too, or reverting the new decision would bring the old one back.
        let target = bare_participant_id(&parsed.session_participant_id);
        decisions.retain(|d| {
            bare_participant_id(d["sessionParticipantId"].as_str().unwrap_or("")) != target
        });
        decisions.push(json!(parsed));
        let put = a.store.put_state_and_doc_atomic(
            &id,
            state_revision,
            &state,
            "aliases",
            alias_revision,
            &json!(next_aliases),
            now(),
        );
        return match put {
            Ok(Ok((revision, aliases_revision))) => {
                emit_record_updated(&a, &id);
                Json(json!({"revision":revision,"aliasesRevision":aliases_revision,"value":state}))
                    .into_response()
            }
            Ok(Err((_, u64::MAX))) => StatusCode::NOT_FOUND.into_response(),
            Ok(Err((key, revision))) => (
                StatusCode::CONFLICT,
                Json(json!({"error":"stale_revision","key":key,"revision":revision})),
            )
                .into_response(),
            Err(e) => api_error(e),
        };
    }
    match a.store.put_state(&id, state_revision, &state, now()) {
        Ok(Ok(revision)) => {
            emit_record_updated(&a, &id);
            Json(json!({"revision":revision,"aliasesRevision":alias_revision,"value":state}))
                .into_response()
        }
        Ok(Err(u64::MAX)) => StatusCode::NOT_FOUND.into_response(),
        Ok(Err(actual)) => (
            StatusCode::CONFLICT,
            Json(json!({"error":"stale_revision","key":"state","revision":actual})),
        )
            .into_response(),
        Err(e) => api_error(e),
    }
}
async fn api_delete_meeting(
    State(a): State<App>,
    axum::extract::Path(id): axum::extract::Path<String>,
    headers: HeaderMap,
) -> Response {
    if let Some(r) = api_origin(&a, &headers) {
        return r;
    }
    if a.tracker
        .lock()
        .unwrap()
        .meeting
        .as_ref()
        .is_some_and(|m| m.instance_id == id)
        || a.store
            .meeting(&id)
            .ok()
            .flatten()
            .is_some_and(|m| m["endedAt"].is_null())
    {
        return (
            StatusCode::CONFLICT,
            Json(json!({"error":"active_meeting"})),
        )
            .into_response();
    }
    match a.store.delete_meeting(&id) {
        Ok(true) => StatusCode::NO_CONTENT.into_response(),
        Ok(false) => StatusCode::NOT_FOUND.into_response(),
        Err(e) => api_error(e),
    }
}
async fn api_export_records(State(a): State<App>, headers: HeaderMap) -> Response {
    if let Some(r) = api_origin(&a, &headers) {
        return r;
    }
    let meetings = match a.store.meetings() {
        Ok(v) => v,
        Err(e) => return api_error(e),
    };
    let mut records = Vec::new();
    for m in meetings {
        let Some(meeting) = a.store.meeting(&m.instance_id).ok().flatten() else {
            continue;
        };
        let events = match a.store.events(&m.instance_id) {
            Ok(v) => v,
            Err(e) => return api_error(e),
        };
        let events: Vec<Value> = events
            .iter()
            .map(|e| stored_event(&m.instance_id, e))
            .collect();
        let config = match record_config(&a.store, true) {
            Ok(config) => config,
            Err(error) => return api_error(error),
        };
        let state = a
            .store
            .get_state(&m.instance_id)
            .map(|x| x.1)
            .unwrap_or(json!({"mode":"generic"}));
        let record = if meeting["source"] == "imported" {
            meeting["importedRecord"].clone()
        } else {
            a.provider
                .try_build_record(&meeting, &events, &config, &state, now())
                .unwrap_or_else(|error| json!({"error":"engine_failed","message":error}))
        };
        records.push(json!({"meeting":meeting,"events":events,"record":record,"state":state}));
    }
    Json(json!({"version":3,"exportedAt":now(),"records":records})).into_response()
}
async fn api_delete_records(
    State(a): State<App>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    if let Some(r) = api_origin(&a, &headers) {
        return r;
    }
    let Some(ids) = body["instanceIds"].as_array() else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let active = a
        .tracker
        .lock()
        .unwrap()
        .meeting
        .as_ref()
        .map(|m| m.instance_id.clone());
    if ids.iter().filter_map(Value::as_str).any(|id| {
        Some(id) == active.as_deref()
            || a.store
                .meeting(id)
                .ok()
                .flatten()
                .is_some_and(|m| m["endedAt"].is_null())
    }) {
        return (
            StatusCode::CONFLICT,
            Json(json!({"error":"active_meeting"})),
        )
            .into_response();
    }
    let mut deleted = 0;
    let mut cleanup_errors = Vec::new();
    for id in ids.iter().filter_map(Value::as_str) {
        match a.store.delete_meeting(id) {
            Ok(true) => {
                deleted += 1;
                if let Err(e) = remove_record_files(&a, id) {
                    log::warn!("failed to clean local files for {id}: {e}");
                    cleanup_errors.push(json!({"instanceId":id,"message":e.to_string()}));
                }
            }
            Ok(false) => {}
            Err(e) => return api_error(e),
        }
    }
    Json(json!({"deleted":deleted,"cleanupErrors":cleanup_errors})).into_response()
}
fn record_config(store: &Store, include_settings: bool) -> anyhow::Result<Value> {
    let [(_, roster), (_, aliases), (_, profiles), (_, settings)] =
        store.get_docs(["roster", "aliases", "profiles", "settings"])?;
    let mut config = json!({"roster":roster,"aliases":aliases,"profiles":profiles});
    if include_settings {
        config["settings"] = settings;
    }
    Ok(config)
}

async fn api_export_backup(State(a): State<App>, headers: HeaderMap) -> Response {
    if let Some(r) = api_origin(&a, &headers) {
        return r;
    }
    let [(_, roster), (_, aliases), (_, profiles), (_, settings), (_, groups)] = match a.store
        .get_docs(["roster", "aliases", "profiles", "settings", "groups"])
    {
        Ok(docs) => docs,
        Err(error) => return api_error(error),
    };
    let meetings = match a.store.meetings() {
        Ok(v) => v,
        Err(e) => return api_error(e),
    };
    let mut records = Vec::new();
    for m in meetings {
        let Some(meeting) = a.store.meeting(&m.instance_id).ok().flatten() else {
            continue;
        };
        let events = match a.store.events(&m.instance_id) {
            Ok(v) => v,
            Err(e) => return api_error(e),
        };
        // Per-meeting state (mode, profile/overrides, decisions, snapshots, captures,
        // export status) so a full restore round-trips everything.
        let state = match a.store.get_state(&m.instance_id) {
            Ok((revision, value)) if revision > 0 => value,
            Ok(_) => Value::Null,
            Err(e) => return api_error(e),
        };
        records.push(json!({"meeting":meeting,"events":events.iter().map(|e|stored_event(&m.instance_id,e)).collect::<Vec<_>>(),"state":state}));
    }
    Json(json!({"version":3,"exportedAt":now(),"rosterPeople":roster,"aliasMappings":aliases,"attendanceProfiles":profiles,"rosterGroups":groups,"settings":settings,"records":records})).into_response()
}
async fn api_restore_backup(
    State(a): State<App>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    if let Some(r) = api_origin(&a, &headers) {
        return r;
    }
    if body["version"].as_u64() != Some(3) && body["schemaVersion"].as_u64() != Some(3) {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({"error":"expected AttendFlow backup v3"})),
        )
            .into_response();
    }
    if a.tracker.lock().unwrap().meeting.is_some() {
        return (
            StatusCode::CONFLICT,
            Json(json!({"error":"active_meeting"})),
        )
            .into_response();
    }
    let (docs, records) = match validate_full_backup(&body) {
        Ok(v) => v,
        Err(message) => {
            return (
                StatusCode::UNPROCESSABLE_ENTITY,
                Json(json!({"error":"validation_error","message":message})),
            )
                .into_response()
        }
    };
    let old_ids = a.store.meetings().unwrap_or_default().into_iter().map(|m|m.instance_id).collect::<Vec<_>>();
    if let Err(e) = a.store.replace_all(&docs, &records, now()) {
        return api_error(e);
    }
    emit_config_changed(&a);
    let retained = records.iter().filter_map(|r|r["meeting"]["instanceId"].as_str()).collect::<std::collections::HashSet<_>>();
    let mut cleanup_errors = Vec::new();
    for id in old_ids.iter().filter(|id| !retained.contains(id.as_str())) {
        if let Err(e) = remove_record_files(&a,id) { log::warn!("failed to clean local files for {id}: {e}"); cleanup_errors.push(json!({"instanceId":id,"message":e.to_string()})); }
    }
    let _ = a.tx.send(json!({"type":"state_updated"}));
    for record in &records {
        if let Some(id) = record["meeting"]["instanceId"].as_str() {
            emit_record_updated(&a, id);
        }
    }
    Json(json!({"records":records.len(),"roster":docs[0].1.as_array().map_or(0, Vec::len),"aliases":docs[1].1.as_array().map_or(0, Vec::len),"profiles":docs[2].1.as_array().map_or(0, Vec::len),"groups":docs[4].1.as_array().map_or(0, Vec::len),"cleanupErrors":cleanup_errors})).into_response()
}
fn backup_counts(value: &Value) -> Value {
    json!({"records":value["records"].as_array().or_else(||value["sessions"].as_array()).map_or(0, Vec::len),"roster":value["rosterPeople"].as_array().map_or(0, Vec::len),"aliases":value["aliasMappings"].as_array().map_or(0, Vec::len),"profiles":value["attendanceProfiles"].as_array().map_or(0, Vec::len),"groups":value["rosterGroups"].as_array().map_or(0, Vec::len)})
}

fn replacement_groups(body: &Value, roster: &Value, profiles: &Value) -> Result<Value, String> {
    let mut groups = incoming_groups(body)?;
    ensure_groups(roster, profiles, &mut groups);
    Ok(json!(groups))
}
fn validate_full_backup(body: &Value) -> Result<(Vec<(String, Value)>, Vec<Value>), String> {
    let fields = [
        ("roster", "rosterPeople"),
        ("aliases", "aliasMappings"),
        ("profiles", "attendanceProfiles"),
        ("settings", "settings"),
    ];
    let mut docs = Vec::new();
    for (key, field) in fields {
        let value = body.get(field).cloned().unwrap_or_else(|| {
            if key == "settings" {
                json!({})
            } else {
                json!([])
            }
        });
        if let Some(error) = config_schema_error(key, &value) {
            return Err(error);
        }
        docs.push((key.to_owned(), value));
    }
    docs.push(("groups".into(), replacement_groups(body, &docs[0].1, &docs[2].1)?));
    let records = if let Some(records) = body["records"].as_array() {
        records.clone()
    } else if let Some(sessions) = body["sessions"].as_array() {
        let mut records = Vec::new();
        for (i, session) in sessions.iter().enumerate() {
            let normalized = normalize_imported_record(session, i)?;
            records.push(json!({"meeting":normalized["meeting"],"events":[]}));
        }
        records
    } else {
        return Err("records or sessions must be an array".to_owned());
    };
    let mut record_ids = std::collections::HashSet::new();
    for (i, record) in records.iter().enumerate() {
        let meeting = &record["meeting"];
        if meeting["instanceId"].as_str().is_none()
            || !meeting["startedAt"].is_u64()
            || !record["events"].is_array()
        {
            return Err(format!("record {i} must contain a meeting with instanceId and startedAt, and an events array"));
        }
        if !record_ids.insert(meeting["instanceId"].as_str().unwrap()) {
            return Err(format!("record {i} has a duplicate instanceId"));
        }
        if meeting["startedAt"].as_u64().unwrap() > i64::MAX as u64 {
            return Err(format!("record {i} has an out-of-range start time"));
        }
        let mut sequences = std::collections::HashSet::new();
        for (j, event) in record["events"].as_array().unwrap().iter().enumerate() {
            if event["seq"].as_u64().is_none()
                || event["at"].as_u64().is_none()
                || event["kind"].as_str().is_none()
            {
                return Err(format!("record {i} event {j} is invalid"));
            }
            if event["seq"].as_u64().unwrap() > i64::MAX as u64
                || event["at"].as_u64().unwrap() > i64::MAX as u64
                || !sequences.insert(event["seq"].as_u64().unwrap())
            {
                return Err(format!(
                    "record {i} event {j} has an invalid or duplicate sequence/timestamp"
                ));
            }
        }
    }
    Ok((docs, records))
}
async fn api_backup_preview(
    State(a): State<App>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    if let Some(r) = api_origin(&a, &headers) {
        return r;
    }
    if body["version"]
        .as_u64()
        .or_else(|| body["schemaVersion"].as_u64())
        != Some(3)
    {
        return (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(json!({"errors":["expected AttendFlow backup v3"]})),
        )
            .into_response();
    }
    let validated = validate_full_backup(&body);
    let errors: Vec<String> = validated.as_ref().err().cloned().into_iter().collect();
    let mut incoming = backup_counts(&body);
    if let Ok((docs, _)) = &validated {
        incoming["groups"] = json!(docs[4].1.as_array().map_or(0, Vec::len));
    }
    let [(_, roster), (_, aliases), (_, profiles), (_, groups)] = match a.store
        .get_docs(["roster", "aliases", "profiles", "groups"])
    {
        Ok(docs) => docs,
        Err(error) => return api_error(error),
    };
    let count = |value: &Value| value.as_array().map_or(0, Vec::len);
    let current = json!({"records":a.store.meetings().map_or(0,|v|v.len()),"roster":count(&roster),"aliases":count(&aliases),"profiles":count(&profiles),"groups":count(&groups)});
    Json(json!({"version":3,"exportedAt":body["exportedAt"],"current":current,"backup":incoming,"errors":errors})).into_response()
}
async fn api_clear_local_data(State(a): State<App>, headers: HeaderMap) -> Response {
    if let Some(r) = api_origin(&a, &headers) {
        return r;
    }
    if a.tracker.lock().unwrap().meeting.is_some() {
        return (
            StatusCode::CONFLICT,
            Json(json!({"error":"active_meeting"})),
        )
            .into_response();
    }
    let profile = json!({"id":"default-all","name":"All participants","description":"Factory default profile","includedSubgroups":[],"lateAfterMinutes":10,"returnWindowMinutes":8,"meetingIds":[],"topicKeywords":[],"groupSortOrder":[],"active":true,"isDefault":true});
    match a.store.clear_all_with_counts(&profile, now()) {
        Ok((records, roster, aliases, profiles, groups)) => {
            emit_config_changed(&a);
            let mut cleanup_errors = Vec::new();
            cleanup_jsonl_files(&a, &mut cleanup_errors);
            let captures = a.log_dir.parent().unwrap_or(&a.log_dir).join("captures");
            if let Err(e) = fs::remove_dir_all(&captures) { if e.kind()!=std::io::ErrorKind::NotFound { log::warn!("failed to clean captures folder: {e}"); cleanup_errors.push(json!({"instanceId":"captures","message":e.to_string()})); } }
            let _ = a.tx.send(json!({"type":"state_updated"}));
            Json(json!({"records":records,"roster":roster,"aliases":aliases,"profiles":profiles,"groups":groups,"cleanupErrors":cleanup_errors}))
                .into_response()
        }
        Err(e) => api_error(e),
    }
}
const PRESET_DOC_KEYS: [&str; 5] = ["roster", "aliases", "profiles", "groups", "settings"];

fn preset_documents(body: &Value) -> Result<Vec<(&'static str, &'static str, Value)>, String> {
    let version = body["version"]
        .as_u64()
        .or_else(|| body["schemaVersion"].as_u64());
    if version != Some(3) {
        return Err("Expected an AttendFlow v3 preset or backup.".into());
    }
    let mut docs = Vec::new();
    for (key, field) in PRESET_DOC_KEYS.into_iter().zip(["rosterPeople", "aliasMappings", "attendanceProfiles"]) {
        let value = body.get(field).ok_or_else(|| format!("Missing {field}."))?;
        if let Some(error) = config_schema_error(key, value) {
            return Err(error);
        }
        docs.push((key, field, value.clone()));
    }
    docs.push(("groups", "rosterGroups", replacement_groups(body, &docs[0].2, &docs[2].2)?));
    let mut person_ids = std::collections::HashSet::new();
    for person in body["rosterPeople"].as_array().unwrap() {
        let id = person["personId"].as_u64().ok_or("Roster entries must be objects with a person ID.")?;
        if !person_ids.insert(id) {
            return Err(format!("Duplicate roster person ID {id}."));
        }
    }
    for alias in body["aliasMappings"].as_array().unwrap() {
        let id = alias["personId"].as_u64().ok_or("Alias entries must be objects with a person ID.")?;
        if !person_ids.contains(&id) {
            return Err(format!("A Zoom name refers to missing roster person ID {id}."));
        }
    }
    if let Some(settings) = body.get("settings") {
        // Desktop can export an empty array for an uninitialized settings document.
        if settings.is_object() {
            docs.push(("settings", "settings", settings.clone()));
        } else if !settings.as_array().is_some_and(Vec::is_empty) {
            return Err("Settings must be an object.".into());
        }
    }
    Ok(docs)
}

fn preset_validation_error(message: String) -> Response {
    Json(json!({"error":"validation_error","message":message}))
        .into_response_with_status(StatusCode::UNPROCESSABLE_ENTITY)
}

async fn api_import_backup_preview(
    State(a): State<App>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    if let Some(r) = api_origin(&a, &headers) {
        return r;
    }
    let docs = match preset_documents(&body) {
        Ok(docs) => docs,
        Err(error) => return preset_validation_error(error),
    };
    let mut current = serde_json::Map::new();
    let mut incoming = serde_json::Map::new();
    let mut revisions = serde_json::Map::new();
    let snapshot = match a.store.get_docs(PRESET_DOC_KEYS) {
        Ok(snapshot) => snapshot,
        Err(error) => return api_error(error),
    };
    for ((key, _, value), (revision, stored)) in docs.into_iter().zip(snapshot) {
        current.insert(key.into(), json!(stored.as_array().map_or(0, Vec::len)));
        incoming.insert(key.into(), json!(value.as_array().map_or(0, Vec::len)));
        revisions.insert(key.into(), json!(revision));
    }
    Json(json!({"current":current,"incoming":incoming,"revisions":revisions})).into_response()
}

async fn api_import_backup(
    State(a): State<App>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    if let Some(r) = api_origin(&a, &headers) {
        return r;
    }
    let preset = match preset_documents(&body) {
        Ok(docs) => docs,
        Err(error) => return preset_validation_error(error),
    };
    let snapshot = match a.store.get_docs(PRESET_DOC_KEYS) {
        Ok(snapshot) => snapshot,
        Err(error) => return api_error(error),
    };
    let mut docs = Vec::new();
    let mut counts = serde_json::Map::new();
    for ((key, field, value), (actual, _)) in preset.into_iter().zip(snapshot) {
        let revision = if let Some(revisions) = body.get("expectedRevisions") {
            let Some(revision) = revisions[key].as_u64() else {
                return preset_validation_error(format!("Missing preview revision for {key}."));
            };
            revision
        } else {
            actual
        };
        counts.insert(field.into(), json!(value.as_array().map_or(0, Vec::len)));
        docs.push((key.to_owned(), revision, value));
    }
    match a.store.put_docs_atomic(&docs, now()) {
        Ok(Ok(_)) => {
            emit_config_changed(&a);
            Json(json!({"imported":counts,"sessionsIgnored":backup_counts(&body)["records"]}))
                .into_response()
        }
        Ok(Err((key, revision))) => Json(json!({"error":"stale_revision","key":key,"revision":revision}))
            .into_response_with_status(StatusCode::CONFLICT),
        Err(error) => api_error(error),
    }
}
#[tokio::test]
async fn roster_csv_preview_api_decodes_and_returns_commit_plan() {
    use http_body_util::BodyExt;
    use tower::ServiceExt;
    let store = Arc::new(
        Store::open(std::env::temp_dir().join(format!("zc-roster-preview-{}.db", now()))).unwrap(),
    );
    let app = App {
            proof: Default::default(),
        tx: broadcast::channel(8).0,
        tracker: Arc::new(Mutex::new(Tracker::default())),
        session: Arc::new(Mutex::new(None)),
        shutdown: Arc::new(AtomicBool::new(false)),
        port: 47812,
        allowed: vec![],
        ui: None,
        log_dir: std::env::temp_dir(),
        store: store.clone(),
        provider: Arc::new(StubRecordProvider),
        record_updates: Arc::new(Mutex::new(Default::default())),
        link: Default::default(),
    };
    let api = Router::new()
        .route(
            "/api/config/:key/import/preview",
            post(api_config_import_preview),
        )
        .route(
            "/api/config/:key/import/commit",
            post(api_config_import_commit),
        )
        .with_state(app);
    let req = axum::http::Request::builder()
        .method("POST")
        .uri("/api/config/roster/import/preview")
        .header("content-type", "application/json")
        .body(axum::body::Body::from(
            json!({"csv":"id,姓名,分组,delete\n,张三,一组,\n99,,,1\n,张三,二组,"}).to_string(),
        ))
        .unwrap();
    let response = api.clone().oneshot(req).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body: Value =
        serde_json::from_slice(&response.into_body().collect().await.unwrap().to_bytes()).unwrap();
    assert_eq!(body["changes"][0]["action"], "Add");
    // The second row (delete of an unknown id) is rejected and skipped, like AttendFlow.
    assert_eq!(body["changes"][1]["action"], "Reject");
    assert_eq!(body["value"].as_array().unwrap().len(), 1);
    assert_eq!(body["changes"][2]["action"], "Reject");
    assert!(body["changes"][2]["notes"].as_str().unwrap_or("").contains("duplicate canonical name") || body["changes"][2]["reason"].as_str().unwrap_or("").contains("duplicate canonical name"), "{}", body["changes"][2]);
    assert_eq!(body["value"][0]["canonicalName"], "张三");
    let req = axum::http::Request::builder()
        .method("POST")
        .uri("/api/config/roster/import/commit")
        .header("content-type", "application/json")
        .body(axum::body::Body::from(
            json!({"revision":body["revision"],"value":body["value"],"changes":body["changes"]})
                .to_string(),
        ))
        .unwrap();
    assert_eq!(api.oneshot(req).await.unwrap().status(), StatusCode::OK);
    assert_eq!(
        store.get_doc("roster").unwrap().1[0]["canonicalName"],
        "张三"
    );
}
#[tokio::test]
async fn alias_csv_preview_resolves_canonical_name_and_commits_atomically() {
    use http_body_util::BodyExt;
    use tower::ServiceExt;
    let store = Arc::new(
        Store::open(std::env::temp_dir().join(format!("zc-alias-preview-{}.db", now()))).unwrap(),
    );
    store.put_doc("roster",0,&json!([{"personId":7,"canonicalName":"毛若水","pinyin":"maoruoshui","group":"","active":true}]),now()).unwrap().unwrap();
    let app = App {
            proof: Default::default(),
        tx: broadcast::channel(8).0,
        tracker: Arc::new(Mutex::new(Tracker::default())),
        session: Arc::new(Mutex::new(None)),
        shutdown: Arc::new(AtomicBool::new(false)),
        port: 47812,
        allowed: vec![],
        ui: None,
        log_dir: std::env::temp_dir(),
        store: store.clone(),
        provider: Arc::new(StubRecordProvider),
        record_updates: Arc::new(Mutex::new(Default::default())),
        link: Default::default(),
    };
    let api = Router::new()
        .route(
            "/api/config/:key/import/preview",
            post(api_config_import_preview),
        )
        .route(
            "/api/config/:key/import/commit",
            post(api_config_import_commit),
        )
        .with_state(app);
    let req = axum::http::Request::builder()
        .method("POST")
        .uri("/api/config/aliases/import/preview")
        .header("content-type", "application/json")
        .body(axum::body::Body::from(
            json!({"csv":"姓名,昵称\n毛若水,小毛"}).to_string(),
        ))
        .unwrap();
    let response = api.clone().oneshot(req).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body: Value =
        serde_json::from_slice(&response.into_body().collect().await.unwrap().to_bytes()).unwrap();
    assert_eq!(body["changes"][0]["action"], "Add");
    assert_eq!(body["value"][0]["personId"], 7);
    let req = axum::http::Request::builder()
        .method("POST")
        .uri("/api/config/aliases/import/commit")
        .header("content-type", "application/json")
        .body(axum::body::Body::from(
            json!({"revision":body["revision"],"value":body["value"],"changes":body["changes"]})
                .to_string(),
        ))
        .unwrap();
    assert_eq!(api.oneshot(req).await.unwrap().status(), StatusCode::OK);
    assert_eq!(store.get_doc("aliases").unwrap().1[0]["zoomName"], "小毛");
}
fn api_origin(a: &App, h: &HeaderMap) -> Option<Response> {
    let o = h.get("origin").and_then(|v| v.to_str().ok());
    if o.is_some() && !origin_allowed(o, a.port, &a.allowed) {
        Some(StatusCode::FORBIDDEN.into_response())
    } else {
        None
    }
}
fn api_error(e: impl std::fmt::Display) -> Response {
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        Json(json!({"error":e.to_string()})),
    )
        .into_response()
}
trait JsonStatus {
    fn into_response_with_status(self, status: StatusCode) -> Response;
}
impl JsonStatus for Json<Value> {
    fn into_response_with_status(self, status: StatusCode) -> Response {
        (status, self).into_response()
    }
}
// ---- R-D attendance proof screenshots (experimental; the owner tests live) ----

/// Folder for one record's proof images: <data dir>/captures/<sanitised instance id>.
fn proof_dir(a: &App, instance_id: &str) -> PathBuf {
    let base = a.log_dir.parent().map(std::path::Path::to_path_buf).unwrap_or_else(|| a.log_dir.clone());
    let clean: String = instance_id.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).collect();
    base.join("captures").join(clean)
}

fn remove_record_files(a: &App, id: &str) -> std::io::Result<()> {
    let log = a.log_dir.join(format!("{id}.jsonl"));
    if let Err(e) = fs::remove_file(log) { if e.kind()!=std::io::ErrorKind::NotFound { return Err(e); } }
    if let Err(e) = fs::remove_dir_all(proof_dir(a,id)) { if e.kind()!=std::io::ErrorKind::NotFound { return Err(e); } }
    Ok(())
}

fn cleanup_jsonl_files(a: &App, errors: &mut Vec<Value>) {
    let entries = match fs::read_dir(&a.log_dir) { Ok(v)=>v, Err(e)=> { if e.kind()!=std::io::ErrorKind::NotFound { log::warn!("failed to read log directory: {e}"); errors.push(json!({"instanceId":"logs","message":e.to_string()})); } return; } };
    for entry in entries.flatten() { let p=entry.path(); if p.extension().is_some_and(|x|x=="jsonl") { if let Err(e)=fs::remove_file(&p) { log::warn!("failed to remove {}: {e}",p.display()); errors.push(json!({"instanceId":p.file_stem().and_then(|x|x.to_str()).unwrap_or("log"),"message":e.to_string()})); } } }
}

/// Only names written by the capture run (`page-NN-<ms>.png`) can be served.
fn valid_proof_file(name: &str) -> bool {
    let Some(rest) = name.strip_prefix("page-").and_then(|r| r.strip_suffix(".png")) else { return false };
    let mut parts = rest.splitn(2, '-');
    let (Some(index), Some(at)) = (parts.next(), parts.next()) else { return false };
    index.len() >= 2 && index.bytes().all(|b| b.is_ascii_digit()) && !at.is_empty() && at.bytes().all(|b| b.is_ascii_digit())
}

/// Appends one capture to the record state, keeping every other field.
fn append_proof_capture(state: &Value, capture: Value) -> Value {
    let mut next = if state.is_object() { state.clone() } else { json!({}) };
    let mut list = next["proofCaptures"].as_array().cloned().unwrap_or_default();
    list.push(capture);
    next["proofCaptures"] = Value::Array(list);
    next
}

/// Error codes the UI maps to messages (apps/desktop-ui/src/lib/proof.ts).
fn proof_error(message: &str) -> (&'static str, String) {
    let (code, detail) = message.split_once(": ").unwrap_or((message, ""));
    let code = match code {
        "not_connected" => "not_connected",
        "window_not_found" => "window_not_found",
        "window_minimized" => "window_minimized",
        "capture_unsupported" => "capture_unsupported",
        "view_switch_failed" => "view_switch_failed",
        _ => "capture_failed",
    };
    (code, if detail.is_empty() { message.to_owned() } else { detail.to_owned() })
}

struct LiveProofDeps<'a> {
    app: &'a App,
    dir: PathBuf,
}
impl LiveProofDeps<'_> {
    /// Issues one async SDK call and waits for its result (`code 1` = success).
    fn call(&self, op: &str, start: impl FnOnce(&Session) -> Result<(), zoom_bridge::BridgeError>) -> Result<i64, String> {
        {
            let guard = self.app.session.lock().unwrap();
            let Some(session) = guard.as_ref() else { return Err("not_connected: Zoom is not connected".into()) };
            start(session).map_err(|e| format!("view_switch_failed: {op}: {e}"))?;
        }
        match self.app.proof.wait_result(op, Duration::from_secs(4)) {
            Some((1, value)) => Ok(value),
            Some((code, _)) => Err(format!("view_switch_failed: {op} returned {code}")),
            None => Err(format!("view_switch_failed: no answer to {op}")),
        }
    }
}
impl crate::proof_run::ProofDeps for LiveProofDeps<'_> {
    fn view_type(&mut self) -> Result<i32, String> {
        match self.call("GetMeetingViewType", |s| s.meeting_view_type(MeetingInstance::Default)) {
            Ok(v) => Ok(v as i32),
            // Fall back to the last view reported by OnMeetingViewTypeChange.
            Err(e) => match self.app.proof.view.load(Ordering::SeqCst) { v if v >= 0 => Ok(v), _ => Err(e) },
        }
    }
    fn switch_view(&mut self, v: i32) -> Result<(), String> {
        self.call("Switch2MeetingView", |s| s.switch_meeting_view(MeetingInstance::Default, zoom_bridge::MeetingViewType::from_i32(v))).map(|_| ())
    }
    fn next_page(&mut self) -> Result<(), String> {
        // At the last page Zoom may refuse; the repeated page then ends the run.
        match self.call("Switch2WallViewPrevOrNextPage", |s| s.wall_view_page(MeetingInstance::Default, true)) {
            Ok(_) => Ok(()),
            Err(e) if e.starts_with("not_connected") => Err(e),
            Err(_) => Ok(()),
        }
    }
    fn capture(&mut self) -> Result<crate::proof::Frame, String> {
        use crate::capture::CaptureError;
        crate::capture::capture_meeting_window().map(|(frame, _)| frame).map_err(|e| match e {
            CaptureError::NotFound => "window_not_found: no Zoom meeting window".into(),
            CaptureError::Minimized => "window_minimized: the Zoom meeting window is minimized".into(),
            CaptureError::Unsupported => "capture_unsupported: Windows Graphics Capture is not available".into(),
            CaptureError::Timeout => "capture_failed: no frame within 2 s".into(),
            CaptureError::Failed(detail) => format!("capture_failed: {detail}"),
        })
    }
    fn sleep(&mut self, ms: u64) { std::thread::sleep(Duration::from_millis(ms)); }
    fn participants(&self) -> Vec<(u32, String, bool)> {
        self.app.tracker.lock().unwrap().users.iter().filter(|u| !u.waiting_room).map(|u| (u.user_id, u.name.clone(), u.video_on)).collect()
    }
    fn save_png(&mut self, file: &str, png: &[u8]) -> Result<(), String> {
        fs::create_dir_all(&self.dir).and_then(|_| fs::write(self.dir.join(file), png)).map_err(|e| format!("capture_failed: saving {file}: {e}"))
    }
}

/// Clears the busy flag even if the capture thread panics.
struct ProofBusy<'a>(&'a crate::proof_run::ProofShared);
impl Drop for ProofBusy<'_> {
    fn drop(&mut self) { self.0.busy.store(false, Ordering::SeqCst); }
}

async fn api_live_proof(State(a): State<App>, headers: HeaderMap) -> Response {
    if let Some(r) = api_origin(&a, &headers) {
        return r;
    }
    let Some(instance_id) = a.tracker.lock().unwrap().meeting.as_ref().map(|m| m.instance_id.clone()) else {
        return (StatusCode::CONFLICT, Json(json!({"error":"no_active_meeting"}))).into_response();
    };
    if a.proof.busy.swap(true, Ordering::SeqCst) {
        return (StatusCode::CONFLICT, Json(json!({"error":"busy"}))).into_response();
    }
    let app = a.clone();
    let id = instance_id.clone();
    let run = tokio::task::spawn_blocking(move || {
        let _busy = ProofBusy(&app.proof);
        app.proof.clear_results();
        let started = now();
        let mut deps = LiveProofDeps { app: &app, dir: proof_dir(&app, &id) };
        let result = crate::proof_run::run_capture(&mut deps, &id, now);
        (started, result)
    })
    .await;
    let (started, result) = match run {
        Ok(v) => v,
        Err(e) => return (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"error":"capture_failed","detail":e.to_string()}))).into_response(),
    };
    let capture_id = format!("proof-{started}");
    let (record, response) = match result {
        Ok(capture) => {
            let pages: Vec<Value> = capture.pages.iter().map(|p| json!({
                "index": p.index, "file": p.file, "at": p.at, "waitedMs": p.waited_ms, "darkTiles": p.dark_tiles,
                "timedOut": p.timed_out, "cameraOnCount": p.camera_on_count,
                "participants": p.participants.iter().map(|(id, name, video)| json!({"userId": id, "name": name, "videoOn": video})).collect::<Vec<_>>(),
            })).collect();
            let n = pages.len();
            (json!({"id": capture_id, "startedAt": started, "finishedAt": now(), "originalView": capture.original_view, "pages": pages}),
             Json(json!({"captureId": capture_id, "pages": n})).into_response())
        }
        Err(message) => {
            let (code, detail) = proof_error(&message);
            log::warn!("proof capture failed: {message}");
            (json!({"id": capture_id, "startedAt": started, "finishedAt": now(), "error": code, "detail": detail, "pages": []}),
             (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"error": code, "detail": detail}))).into_response())
        }
    };
    // Keep a record of the attempt (pages or error) in the record state; retry once on a stale revision.
    for _ in 0..2 {
        let Ok((revision, state)) = a.store.get_state(&instance_id) else { break };
        match a.store.put_state(&instance_id, revision, &append_proof_capture(&state, record.clone()), now()) {
            Ok(Ok(_)) => { emit_record_updated(&a, &instance_id); break; }
            Ok(Err(_)) => continue,
            Err(e) => { log::error!("save proof capture: {e}"); break; }
        }
    }
    response
}

async fn api_proof_file(State(a): State<App>, headers: HeaderMap, axum::extract::Path((id, file)): axum::extract::Path<(String, String)>) -> Response {
    if let Some(r) = api_origin(&a, &headers) {
        return r;
    }
    if !valid_proof_file(&file) || !matches!(a.store.meeting(&id), Ok(Some(_))) {
        return StatusCode::NOT_FOUND.into_response();
    }
    match fs::read(proof_dir(&a, &id).join(&file)) {
        Ok(bytes) => ([(axum::http::header::CONTENT_TYPE, "image/png"), (axum::http::header::CACHE_CONTROL, "private, max-age=31536000, immutable")], bytes).into_response(),
        Err(_) => StatusCode::NOT_FOUND.into_response(),
    }
}

fn emit_record_updated(a: &App, id: &str) {
    let id = id.to_owned();
    let generation = {
        let mut g = a.record_updates.lock().unwrap();
        let n = g.entry(id.clone()).or_insert(0);
        *n += 1;
        *n
    };
    let updates = a.record_updates.clone();
    let tx = a.tx.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(500));
        if updates.lock().unwrap().get(&id) == Some(&generation) {
            let _ = tx.send(json!({"type":"record_updated","instanceId":id}));
        }
    });
}
fn import_logs(a: &App, dir: &std::path::Path) {
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().is_some_and(|x| x == "jsonl") {
                if let Err(e) = a.store.import_jsonl(&path) {
                    log::warn!("could not import {}: {e}", path.display());
                }
            }
        }
    }
}
fn seed_fake_meeting(a: &App) {
    let mut tracker = a.tracker.lock().unwrap();
    tracker.connected = true;
    tracker.users = vec![
        User {
            user_id: 101,
            name: "Ada Lovelace".into(),
            host: false,
            myself: false,
            waiting_room: false,
            audio_muted: false,
            video_on: true,
            audio_type: 1,
            raised_hand: false,
            talking: false,
            spotlighted: false,
        },
        User {
            user_id: 102,
            name: "毛若水".into(),
            host: false,
            myself: false,
            waiting_room: false,
            audio_muted: true,
            video_on: false,
            audio_type: 1,
            raised_hand: false,
            talking: false,
            spotlighted: false,
        },
    ];
    // Dev/screenshot aid: ZC_FAKE_USERS=N seeds N more varied participants (camera, mic, hands, phone).
    let extra = std::env::var("ZC_FAKE_USERS").ok().and_then(|v| v.parse::<u32>().ok()).unwrap_or(0).min(500);
    for k in 0..extra {
        tracker.users.push(User {
            user_id: 200 + k,
            name: format!("Guest {:03}", k + 1),
            host: false,
            myself: false,
            waiting_room: false,
            audio_muted: k % 4 != 0,
            video_on: k % 3 != 0,
            audio_type: if k % 11 == 5 { 2 } else if k % 13 == 7 { 0 } else { 1 },
            raised_hand: k % 9 == 2,
            talking: false,
            spotlighted: false,
        });
    }
    let events = tracker.start_with_snapshot(
        "fake-47812".into(),
        "Fake attendance demo".into(),
        1,
        status::MEETING_STATUS_INMEETING,
        None,
    );
    drop(tracker);
    publish(a, events);
}

#[tokio::test]
async fn fake_record_api_returns_attendflow_row_shape() {
    use http_body_util::BodyExt;
    use tower::ServiceExt;
    let store = Arc::new(
        Store::open(std::env::temp_dir().join(format!("zc-record-api-{}.db", now()))).unwrap(),
    );
    let meeting = json!({"instanceId":"fake-1","meetingNumber":"1","topic":"Fake","startedAt":1000,"isHost":false});
    store.upsert_meeting(&meeting, None, 1).unwrap();
    store
        .append_event(
            "fake-1",
            1,
            1000,
            "instance_started",
            &json!({"meeting":meeting}),
        )
        .unwrap();
    store
        .append_event(
            "fake-1",
            2,
            2000,
            "users",
            &json!({"action":"add","users":[{"userId":7,"name":"Ada"}]}),
        )
        .unwrap();
    let app = App {
            proof: Default::default(),
        tx: broadcast::channel(8).0,
        tracker: Arc::new(Mutex::new(Tracker::default())),
        session: Arc::new(Mutex::new(None)),
        shutdown: Arc::new(AtomicBool::new(false)),
        port: 47812,
        allowed: vec![],
        ui: None,
        log_dir: std::env::temp_dir(),
        store,
        provider: Arc::new(StubRecordProvider),
        record_updates: Arc::new(Mutex::new(Default::default())),
        link: Default::default(),
    };
    let api = Router::new()
        .route("/api/meetings/:id/record", get(api_record))
        .with_state(app);
    let response = api
        .oneshot(
            axum::http::Request::builder()
                .uri("/api/meetings/fake-1/record")
                .body(axum::body::Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let value: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(value["rows"][0]["zoomName"], "Ada");
    assert_eq!(value["rows"][0]["currentStatus"], "present");
    assert_eq!(value["summary"]["seen"], 1);
}
#[tokio::test]
async fn record_state_captures_persist_and_export_marks_downloaded() {
    use http_body_util::BodyExt;
    use tower::ServiceExt;
    let store = Arc::new(
        Store::open(std::env::temp_dir().join(format!("zc-export-state-{}.db", now()))).unwrap(),
    );
    let meeting = json!({"instanceId":"export-meeting","meetingNumber":"42","topic":"Export test","startedAt":1000,"isHost":false});
    store.upsert_meeting(&meeting, None, 1).unwrap();
    let app = App {
            proof: Default::default(),
        tx: broadcast::channel(8).0,
        tracker: Arc::new(Mutex::new(Tracker::default())),
        session: Arc::new(Mutex::new(None)),
        shutdown: Arc::new(AtomicBool::new(false)),
        port: 47812,
        allowed: vec![],
        ui: None,
        log_dir: std::env::temp_dir(),
        store: store.clone(),
        provider: Arc::new(StubRecordProvider),
        record_updates: Arc::new(Mutex::new(Default::default())),
        link: Default::default(),
    };
    let api = Router::new()
        .route(
            "/api/meetings/:id/state",
            get(api_get_state).put(api_put_state),
        )
        .route("/api/meetings/:id/export", get(api_record_export))
        .with_state(app);
    let captured = json!({"mode":"generic","manualSnapshots":[{"id":"snap-1","timestamp":"2026-11-17T00:00:00Z","participants":[{"screenName":"Ada","location":"meeting","matchStatus":"matched"}]}],"raiseHandCaptures":[{"id":"hands-1","timestamp":"2026-11-17T00:01:00Z","screenNames":["Ada"],"totalCount":1}],"raiseHandEntries":[{"participantUUID":"7","screenName":"Ada","action":"raise"}],"needsExport":true});
    let put = api
        .clone()
        .oneshot(
            axum::http::Request::builder()
                .method("PUT")
                .uri("/api/meetings/export-meeting/state")
                .header("content-type", "application/json")
                .body(axum::body::Body::from(
                    json!({"revision":0,"value":captured}).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(put.status(), StatusCode::OK);
    let export = api
        .oneshot(
            axum::http::Request::builder()
                .uri("/api/meetings/export-meeting/export?kind=json&language=en")
                .body(axum::body::Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(export.status(), StatusCode::OK);
    let bundle: Value =
        serde_json::from_slice(&export.into_body().collect().await.unwrap().to_bytes()).unwrap();
    assert_eq!(bundle["version"], 3);
    assert_eq!(
        bundle["session"]["manualSnapshots"][0]["participants"][0]["screenName"],
        "Ada"
    );
    assert_eq!(bundle["session"]["raiseHandCaptures"][0]["totalCount"], 1);
    let (_, saved) = store.get_state("export-meeting").unwrap();
    assert!(!saved["exportedAt"].is_null());
    assert_eq!(saved["needsExport"], false);
}
#[tokio::test]
async fn custom_name_saved_trimmed_and_listed() {
    use http_body_util::BodyExt;
    use tower::ServiceExt;
    let store = Arc::new(
        Store::open(std::env::temp_dir().join(format!("zc-custom-name-{}.db", now()))).unwrap(),
    );
    store.upsert_meeting(&json!({"instanceId":"named","meetingNumber":"42","topic":"Default topic","startedAt":1000,"isHost":false}), None, 1).unwrap();
    let app = App {
            proof: Default::default(),
        tx: broadcast::channel(8).0,
        tracker: Arc::new(Mutex::new(Tracker::default())),
        session: Arc::new(Mutex::new(None)),
        shutdown: Arc::new(AtomicBool::new(false)),
        port: 47812,
        allowed: vec![],
        ui: None,
        log_dir: std::env::temp_dir(),
        store: store.clone(),
        provider: Arc::new(StubRecordProvider),
        record_updates: Arc::new(Mutex::new(Default::default())),
        link: Default::default(),
    };
    let api = Router::new()
        .route("/api/meetings", get(api_meetings))
        .route("/api/meetings/:id", get(api_meeting))
        .route("/api/meetings/:id/state", get(api_get_state).put(api_put_state))
        .with_state(app);
    let put = |revision: u64, name: String| {
        axum::http::Request::builder()
            .method("PUT")
            .uri("/api/meetings/named/state")
            .header("content-type", "application/json")
            .body(axum::body::Body::from(json!({"revision":revision,"value":{"customName":name}}).to_string()))
            .unwrap()
    };
    let get = |uri: &str| axum::http::Request::builder().uri(uri).body(axum::body::Body::empty()).unwrap();
    assert_eq!(api.clone().oneshot(put(0, "  Part 2  ".into())).await.unwrap().status(), StatusCode::OK);
    assert_eq!(store.get_state("named").unwrap().1["customName"], "Part 2");
    let list: Value = serde_json::from_slice(&api.clone().oneshot(get("/api/meetings")).await.unwrap().into_body().collect().await.unwrap().to_bytes()).unwrap();
    assert_eq!(list[0]["customName"], "Part 2");
    assert_eq!(list[0]["topic"], "Default topic");
    let one: Value = serde_json::from_slice(&api.clone().oneshot(get("/api/meetings/named")).await.unwrap().into_body().collect().await.unwrap().to_bytes()).unwrap();
    assert_eq!(one["customName"], "Part 2");
    // Over-long names are cut to 100 characters; a blank name restores the default.
    assert_eq!(api.clone().oneshot(put(1, "名".repeat(150))).await.unwrap().status(), StatusCode::OK);
    assert_eq!(store.get_state("named").unwrap().1["customName"].as_str().unwrap().chars().count(), 100);
    assert_eq!(api.clone().oneshot(put(2, "   ".into())).await.unwrap().status(), StatusCode::OK);
    assert!(store.get_state("named").unwrap().1.get("customName").is_none());
    let list: Value = serde_json::from_slice(&api.oneshot(get("/api/meetings")).await.unwrap().into_body().collect().await.unwrap().to_bytes()).unwrap();
    assert!(list[0].get("customName").is_none());
}
#[tokio::test]
async fn full_backup_round_trip_keeps_meeting_state() {
    use http_body_util::BodyExt;
    use tower::ServiceExt;
    let store = Arc::new(
        Store::open(std::env::temp_dir().join(format!("zc-api-roundtrip-{}.db", now()))).unwrap(),
    );
    store.upsert_meeting(&json!({"instanceId":"m1","meetingNumber":"1","topic":"Demo","startedAt":1,"isHost":false}),Some((5,"ended".into())),1).unwrap();
    let saved = json!({"mode":"roster","customName":"Week 3 – part 1","selectedProfileId":"p1","manualSnapshots":[{"id":"s1","participants":[]}],"reconciliationDecisions":[{"id":"d1","action":"guest"}],"exportedAt":9});
    store.put_state("m1", 0, &saved, 2).unwrap().unwrap();
    let (tx, _) = broadcast::channel(8);
    let app = App {
            proof: Default::default(),
        tx,
        tracker: Arc::new(Mutex::new(Tracker::default())),
        session: Arc::new(Mutex::new(None)),
        shutdown: Arc::new(AtomicBool::new(false)),
        port: 47812,
        allowed: vec![],
        ui: None,
        log_dir: std::env::temp_dir(),
        store: store.clone(),
        provider: Arc::new(StubRecordProvider),
        record_updates: Arc::new(Mutex::new(Default::default())),
        link: Default::default(),
    };
    let api = Router::new()
        .route("/api/backup", get(api_export_backup).post(api_restore_backup))
        .with_state(app);
    let req = axum::http::Request::builder().uri("/api/backup").body(axum::body::Body::empty()).unwrap();
    let exported = api.clone().oneshot(req).await.unwrap();
    assert_eq!(exported.status(), StatusCode::OK);
    let backup: Value = serde_json::from_slice(&exported.into_body().collect().await.unwrap().to_bytes()).unwrap();
    assert_eq!(backup["records"][0]["state"], saved);
    store.put_state("m1", 1, &json!({"mode":"generic"}), 3).unwrap().unwrap();
    let req = axum::http::Request::builder()
        .method("POST")
        .uri("/api/backup")
        .header("content-type", "application/json")
        .body(axum::body::Body::from(backup.to_string()))
        .unwrap();
    assert_eq!(api.clone().oneshot(req).await.unwrap().status(), StatusCode::OK);
    assert_eq!(store.get_state("m1").unwrap().1, saved);
}
#[tokio::test]
async fn focus_link_only_focuses_and_never_starts_sign_in() {
    let (app, _) = deletion_test_app("focus-link");
    let api = link_routes().with_state(app.clone());
    let post = |origin: &'static str| {
        axum::http::Request::post("/api/link")
            .header("host", "127.0.0.1:47812")
            .header("origin", origin)
            .header("content-type", "application/json")
            .body(axum::body::Body::from(
                json!({"url": zoom_auth::applink::FOCUS_LINK}).to_string(),
            ))
            .unwrap()
    };
    use http_body_util::BodyExt;
    use tower::ServiceExt;
    let res = api.clone().oneshot(post("http://127.0.0.1:47812")).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let body: Value = serde_json::from_slice(&res.into_body().collect().await.unwrap().to_bytes()).unwrap();
    assert_eq!(body, json!({"ok":true,"action":"focus"}));
    assert!(!app.link.auth.lock().unwrap().attempts.is_active());
    let denied = api.oneshot(post("http://localhost:47812")).await.unwrap();
    assert_eq!(denied.status(), StatusCode::FORBIDDEN);
}
#[cfg(test)]
fn deletion_test_app(tag: &str) -> (App, PathBuf) {
    let root = std::env::temp_dir().join(format!("zc-delete-{tag}-{}", now()));
    let log_dir = root.join("meetings");
    fs::create_dir_all(&log_dir).unwrap();
    let store = Arc::new(Store::open(root.join("data.db")).unwrap());
    let (tx, _) = broadcast::channel(8);
    let app = App {
        proof: Default::default(),
        tx,
        tracker: Arc::new(Mutex::new(Tracker::default())),
        session: Arc::new(Mutex::new(None)),
        shutdown: Arc::new(AtomicBool::new(false)),
        port: 47812,
        allowed: vec![],
        ui: None,
        log_dir: log_dir.clone(),
        store,
        provider: Arc::new(StubRecordProvider),
        record_updates: Arc::new(Mutex::new(Default::default())),
        link: Default::default(),
    };
    (app, log_dir)
}
/// Writes an ended meeting's JSONL log plus a proof screenshot and imports it, like a
/// meeting recorded by the live path.
#[cfg(test)]
fn seed_logged_meeting(app: &App, log_dir: &std::path::Path, id: &str) {
    let log = log_dir.join(format!("{id}.jsonl"));
    let text = format!(
        "{{\"type\":\"event\",\"seq\":1,\"at\":100,\"instanceId\":\"{id}\",\"kind\":\"instance_started\",\"meeting\":{{\"instanceId\":\"{id}\",\"meetingNumber\":\"1\",\"topic\":\"Class\",\"startedAt\":100,\"isHost\":false}}}}\n{{\"type\":\"event\",\"seq\":2,\"at\":200,\"instanceId\":\"{id}\",\"kind\":\"instance_ended\",\"reason\":\"ended\"}}\n"
    );
    fs::write(&log, text).unwrap();
    app.store.import_jsonl(&log).unwrap();
    let proof = proof_dir(app, id);
    fs::create_dir_all(&proof).unwrap();
    fs::write(proof.join("page-01-1.png"), b"png").unwrap();
    assert!(app.store.meeting(id).unwrap().is_some());
}
#[cfg(test)]
async fn call_json(api: &Router, method: &str, uri: &str, body: Value) -> (StatusCode, Value) {
    use http_body_util::BodyExt;
    use tower::ServiceExt;
    let req = axum::http::Request::builder()
        .method(method)
        .uri(uri)
        .header("content-type", "application/json")
        .body(axum::body::Body::from(body.to_string()))
        .unwrap();
    let res = api.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}
#[tokio::test]
async fn deleting_a_record_removes_its_log_and_screenshots_for_good() {
    let (app, log_dir) = deletion_test_app("one");
    seed_logged_meeting(&app, &log_dir, "gone-1");
    seed_logged_meeting(&app, &log_dir, "kept-1");
    let api = Router::new().route("/api/records/delete", post(api_delete_records)).with_state(app.clone());
    let (status, body) = call_json(&api, "POST", "/api/records/delete", json!({"instanceIds":["gone-1"]})).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["deleted"], 1);
    assert_eq!(body["cleanupErrors"], json!([]));
    assert!(!log_dir.join("gone-1.jsonl").exists());
    assert!(!proof_dir(&app, "gone-1").exists());
    assert!(log_dir.join("kept-1.jsonl").exists());
    assert!(proof_dir(&app, "kept-1").exists());
    // A restart replays the remaining logs; the deleted record must not come back.
    import_logs(&app, &log_dir);
    assert!(app.store.meeting("gone-1").unwrap().is_none());
    assert!(app.store.meeting("kept-1").unwrap().is_some());
}
#[tokio::test]
async fn clear_local_data_removes_all_logs_and_screenshots_for_good() {
    let (app, log_dir) = deletion_test_app("all");
    seed_logged_meeting(&app, &log_dir, "a-1");
    seed_logged_meeting(&app, &log_dir, "b-1");
    let captures = log_dir.parent().unwrap().join("captures");
    assert!(captures.exists());
    let api = Router::new().route("/api/local-data", axum::routing::delete(api_clear_local_data)).with_state(app.clone());
    let (status, body) = call_json(&api, "DELETE", "/api/local-data", Value::Null).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["records"], 2);
    assert_eq!(body["cleanupErrors"], json!([]));
    assert!(!log_dir.join("a-1.jsonl").exists() && !log_dir.join("b-1.jsonl").exists());
    assert!(!captures.exists());
    import_logs(&app, &log_dir);
    assert!(app.store.meetings().unwrap().is_empty());
}
#[tokio::test]
async fn restoring_a_backup_removes_files_of_records_it_replaces() {
    let (app, log_dir) = deletion_test_app("restore");
    seed_logged_meeting(&app, &log_dir, "kept-2");
    let api = Router::new()
        .route("/api/backup", get(api_export_backup).post(api_restore_backup))
        .with_state(app.clone());
    let (status, backup) = call_json(&api, "GET", "/api/backup", Value::Null).await;
    assert_eq!(status, StatusCode::OK);
    seed_logged_meeting(&app, &log_dir, "dropped-2");
    let (status, body) = call_json(&api, "POST", "/api/backup", backup).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["cleanupErrors"], json!([]));
    assert!(!log_dir.join("dropped-2.jsonl").exists());
    assert!(!proof_dir(&app, "dropped-2").exists());
    assert!(log_dir.join("kept-2.jsonl").exists(), "logs of records in the backup stay");
    import_logs(&app, &log_dir);
    assert!(app.store.meeting("dropped-2").unwrap().is_none());
    assert!(app.store.meeting("kept-2").unwrap().is_some());
}
#[tokio::test]
async fn backup_import_revision_conflict_and_state_notification() {
    use http_body_util::BodyExt;
    use tower::ServiceExt;
    let store = Arc::new(
        Store::open(std::env::temp_dir().join(format!("zc-api-import-{}.db", now()))).unwrap(),
    );
    store.upsert_meeting(&json!({"instanceId":"m1","meetingNumber":"1","topic":"Demo","startedAt":1,"isHost":false}),None,1).unwrap();
    let saved_event = json!({"example":"saved"});
    store.append_event("m1", 1, 1, "note", &saved_event).unwrap();
    let saved_settings = json!({"exportLanguage":"zh"});
    store.put_doc("settings", 0, &saved_settings, 1).unwrap().unwrap();
    let (tx, _) = broadcast::channel(8);
    let mut updates = tx.subscribe();
    let app = App {
            proof: Default::default(),
        tx,
        tracker: Arc::new(Mutex::new(Tracker::default())),
        session: Arc::new(Mutex::new(None)),
        shutdown: Arc::new(AtomicBool::new(false)),
        port: 47812,
        allowed: vec![],
        ui: None,
        log_dir: std::env::temp_dir(),
        store: store.clone(),
        provider: Arc::new(StubRecordProvider),
        record_updates: Arc::new(Mutex::new(Default::default())),
        link: Default::default(),
    };
    let api = Router::new()
        .route("/api/import/attendflow-backup", post(api_import_backup))
        .route("/api/import/attendflow-backup/preview", post(api_import_backup_preview))
        .route(
            "/api/backup",
            get(api_export_backup).post(api_restore_backup),
        )
        .route("/api/backup/preview", post(api_backup_preview))
        .route("/api/records/export", get(api_export_records))
        .route("/api/records/delete", post(api_delete_records))
        .route("/api/config/:key", get(api_get_config).put(api_put_config))
        .route(
            "/api/meetings/:id",
            get(api_meeting).delete(api_delete_meeting),
        )
        .route(
            "/api/meetings/:id/state",
            get(api_get_state).put(api_put_state),
        )
        .with_state(app);
    let mut backup = json!({"version":3,
        "rosterPeople":[{"personId":1,"canonicalName":"Ada Lovelace","pinyin":"ada lovelace","group":"","active":true}],
        "aliasMappings":[{"zoomName":"Ada","personId":1,"notes":""}],
        "attendanceProfiles":[{"id":"default","name":"Default","includedSubgroups":[],"lateAfterMinutes":10,"returnWindowMinutes":8,"meetingIds":[],"topicKeywords":[],"groupSortOrder":[],"active":true}],
        "sessions":[{},{}]});
    let post_backup = |path: &str, value: &Value| {
        axum::http::Request::builder()
            .method("POST")
            .uri(path)
            .header("content-type", "application/json")
            .body(axum::body::Body::from(value.to_string()))
            .unwrap()
    };
    let endpoint = "/api/import/attendflow-backup";
    let preview_req = post_backup("/api/import/attendflow-backup/preview", &backup);
    let preview_response = api.clone().oneshot(preview_req).await.unwrap();
    assert_eq!(preview_response.status(), StatusCode::OK);
    let preview: Value = serde_json::from_slice(&preview_response.into_body().collect().await.unwrap().to_bytes()).unwrap();
    assert_eq!(preview["current"], json!({"roster":0,"aliases":0,"profiles":0,"groups":0}));
    assert_eq!(preview["incoming"], json!({"roster":1,"aliases":1,"profiles":1,"groups":0}));
    assert_eq!(store.get_doc("roster").unwrap().0, 0);
    backup["expectedRevisions"] = preview["revisions"].clone();
    let committed = api.clone().oneshot(post_backup(endpoint, &backup)).await.unwrap();
    assert_eq!(committed.status(), StatusCode::OK);
    assert_eq!(
        updates.try_recv().unwrap(),
        json!({"type":"config_changed"})
    );
    assert_eq!(store.get_doc("settings").unwrap(), (1, saved_settings));
    assert_eq!(store.events("m1").unwrap()[0].payload, saved_event);
    let mut stale_backup = backup.clone();
    stale_backup["expectedRevisions"]["roster"] = json!(1);
    stale_backup["rosterPeople"][0]["canonicalName"] = json!("Changed name");
    let stale = api.clone().oneshot(post_backup(endpoint, &stale_backup)).await.unwrap();
    assert_eq!(stale.status(), StatusCode::CONFLICT);
    assert_eq!(store.get_doc("roster").unwrap().1, backup["rosterPeople"]);
    let records_only = json!({"version":3,"records":[]});
    let rejected = api.clone().oneshot(post_backup(endpoint, &records_only)).await.unwrap();
    assert_eq!(rejected.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(store.get_doc("roster").unwrap().0, 1);
    assert_eq!(
        store
            .get_doc("profiles")
            .unwrap()
            .1
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let preview_backup = json!({"version":3,"exportedAt":7,"rosterPeople":[],"aliasMappings":[],"attendanceProfiles":[],"settings":{},"records":[{"meeting":{"instanceId":"m2","meetingNumber":"2","startedAt":2,"isHost":false},"events":[]}]});
    let preview_req = axum::http::Request::builder()
        .method("POST")
        .uri("/api/backup/preview")
        .header("content-type", "application/json")
        .body(axum::body::Body::from(preview_backup.to_string()))
        .unwrap();
    let preview_response = api.clone().oneshot(preview_req).await.unwrap();
    assert_eq!(preview_response.status(), StatusCode::OK);
    let preview: Value = serde_json::from_slice(
        &preview_response
            .into_body()
            .collect()
            .await
            .unwrap()
            .to_bytes(),
    )
    .unwrap();
    assert_eq!(preview["current"]["records"], 1);
    assert_eq!(preview["backup"]["records"], 1);
    assert_eq!(preview["errors"], json!([]));
    let invalid = json!({"version":3,"rosterPeople":"bad","aliasMappings":[],"attendanceProfiles":[],"settings":{},"records":[]});
    let invalid_req = axum::http::Request::builder()
        .method("POST")
        .uri("/api/backup")
        .header("content-type", "application/json")
        .body(axum::body::Body::from(invalid.to_string()))
        .unwrap();
    assert_eq!(
        api.clone().oneshot(invalid_req).await.unwrap().status(),
        StatusCode::UNPROCESSABLE_ENTITY
    );
    assert!(store.meeting("m1").unwrap().is_some());
    let req = axum::http::Request::builder()
        .uri("/api/backup")
        .body(axum::body::Body::empty())
        .unwrap();
    let exported = api.clone().oneshot(req).await.unwrap();
    assert_eq!(exported.status(), StatusCode::OK);
    let req = axum::http::Request::builder()
        .uri("/api/records/export")
        .body(axum::body::Body::empty())
        .unwrap();
    let exported = api.clone().oneshot(req).await.unwrap();
    assert_eq!(exported.status(), StatusCode::OK);
    let req = axum::http::Request::builder()
        .method("POST")
        .uri("/api/records/delete")
        .header("content-type", "application/json")
        .body(axum::body::Body::from(r#"{"instanceIds":["m1"]}"#))
        .unwrap();
    assert_eq!(
        api.clone().oneshot(req).await.unwrap().status(),
        StatusCode::CONFLICT
    );
    let stale = json!({"revision":0,"value":[]});
    let req = axum::http::Request::builder()
        .method("PUT")
        .uri("/api/config/roster")
        .header("content-type", "application/json")
        .body(axum::body::Body::from(stale.to_string()))
        .unwrap();
    assert_eq!(
        api.clone().oneshot(req).await.unwrap().status(),
        StatusCode::CONFLICT
    );
    let req = axum::http::Request::builder()
        .method("DELETE")
        .uri("/api/meetings/m1")
        .body(axum::body::Body::empty())
        .unwrap();
    assert_eq!(
        api.clone().oneshot(req).await.unwrap().status(),
        StatusCode::CONFLICT
    );
    assert_eq!(
        updates.try_recv(),
        Err(broadcast::error::TryRecvError::Empty)
    );
    let state = json!({"revision":0,"value":{"mode":"roster"}});
    let req = axum::http::Request::builder()
        .method("PUT")
        .uri("/api/meetings/m1/state")
        .header("content-type", "application/json")
        .body(axum::body::Body::from(state.to_string()))
        .unwrap();
    assert_eq!(api.oneshot(req).await.unwrap().status(), StatusCode::OK);
    let update = tokio::time::timeout(Duration::from_secs(2), updates.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(update["type"], "record_updated");
    assert_eq!(update["instanceId"], "m1");
}

#[tokio::test]
async fn reconciliation_decision_replaces_a_legacy_prefixed_decision() {
    use tower::ServiceExt;
    let store = Arc::new(
        Store::open(std::env::temp_dir().join(format!("zc-reconcile-legacy-{}.db", now()))).unwrap(),
    );
    store.upsert_meeting(&json!({"instanceId":"rec-2","meetingNumber":"1","topic":"Demo","startedAt":1,"isHost":false}),None,1).unwrap();
    let app = App {
        proof: Default::default(),
        tx: broadcast::channel(8).0,
        tracker: Arc::new(Mutex::new(Tracker::default())),
        session: Arc::new(Mutex::new(None)),
        shutdown: Arc::new(AtomicBool::new(false)),
        port: 47812,
        allowed: vec![],
        ui: None,
        log_dir: std::env::temp_dir(),
        store: store.clone(),
        provider: Arc::new(StubRecordProvider),
        record_updates: Arc::new(Mutex::new(Default::default())),
        link: Default::default(),
    };
    let api = Router::new()
        .route(
            "/api/meetings/:id/reconciliation",
            post(api_reconciliation_decision),
        )
        .with_state(app);
    let legacy = json!({"id":"old","sessionParticipantId":"participant:p9","zoomName":"Nick","zoomNameAtDecision":"Nick","action":"guest","createdAt":"2026-11-17T00:00:00Z"});
    let fresh = json!({"id":"new","sessionParticipantId":"p9","zoomName":"Nick","zoomNameAtDecision":"Nick","action":"guest","createdAt":"2026-11-18T00:00:00Z"});
    let body = json!({"revision":0,"aliasesRevision":0,"value":{"mode":"roster","reconciliationDecisions":[legacy]},"decision":fresh});
    let req = axum::http::Request::builder()
        .method("POST")
        .uri("/api/meetings/rec-2/reconciliation")
        .header("content-type", "application/json")
        .body(axum::body::Body::from(body.to_string()))
        .unwrap();
    let res = api.oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let decisions = store.get_state("rec-2").unwrap().1["reconciliationDecisions"].clone();
    let ids: Vec<&str> = decisions
        .as_array()
        .unwrap()
        .iter()
        .map(|d| d["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, vec!["new"], "the legacy `participant:` decision must be replaced");
}

#[tokio::test]
async fn reconciliation_decisions_commit_aliases_atomically_and_revert_keeps_aliases() {
    use http_body_util::BodyExt;
    use tower::ServiceExt;
    let store = Arc::new(
        Store::open(std::env::temp_dir().join(format!("zc-reconcile-{}.db", now()))).unwrap(),
    );
    store.upsert_meeting(&json!({"instanceId":"rec-1","meetingNumber":"1","topic":"Demo","startedAt":1,"isHost":false}),None,1).unwrap();
    store
        .put_doc(
            "roster",
            0,
            &json!([
                {"personId":1,"canonicalName":"Ada Lovelace","pinyin":"ada lovelace","active":true},
                {"personId":2,"canonicalName":"Grace Hopper","pinyin":"grace hopper","active":true}
            ]),
            now(),
        )
        .unwrap()
        .unwrap();
    store.put_doc("aliases",0,&json!([{"zoomName":"Known Nick","personId":2,"notes":""},{"zoomName":"Guest Nick","personId":1,"notes":""},{"zoomName":"Shared Nick","personId":1,"notes":""}]),now()).unwrap().unwrap();
    let app = App {
            proof: Default::default(),
        tx: broadcast::channel(8).0,
        tracker: Arc::new(Mutex::new(Tracker::default())),
        session: Arc::new(Mutex::new(None)),
        shutdown: Arc::new(AtomicBool::new(false)),
        port: 47812,
        allowed: vec![],
        ui: None,
        log_dir: std::env::temp_dir(),
        store: store.clone(),
        provider: Arc::new(StubRecordProvider),
        record_updates: Arc::new(Mutex::new(Default::default())),
        link: Default::default(),
    };
    let api = Router::new()
        .route(
            "/api/meetings/:id/reconciliation",
            post(api_reconciliation_decision),
        )
        .route("/api/meetings/:id/state", get(api_get_state))
        .with_state(app);
    async fn post_decision(api: &Router, body: Value) -> axum::http::Response<axum::body::Body> {
        let req = axum::http::Request::builder()
            .method("POST")
            .uri("/api/meetings/rec-1/reconciliation")
            .header("content-type", "application/json")
            .body(axum::body::Body::from(body.to_string()))
            .unwrap();
        api.clone().oneshot(req).await.unwrap()
    }
    let decision = |id: &str, name: &str, action: &str, person: Option<u64>| {
        let mut d = json!({"id":id,"sessionParticipantId":id,"zoomName":name,"zoomNameAtDecision":name,"action":action,"createdAt":"2026-11-17T00:00:00Z"});
        if let Some(p) = person {
            d["personId"] = json!(p)
        }
        d
    };
    let state = json!({"mode":"roster","decisions":[]});
    let conflict=post_decision(&api,json!({"revision":0,"aliasesRevision":1,"value":state,"decision":decision("d0","Known Nick","match",Some(1))})).await;
    assert_eq!(conflict.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(
        store.get_state("rec-1").unwrap().0,
        0,
        "alias conflict must not write the decision"
    );
    assert_eq!(store.get_doc("aliases").unwrap().1[0]["personId"], 2);
    let matched=post_decision(&api,json!({"revision":0,"aliasesRevision":1,"value":state,"decision":decision("d1","New Nick","match",Some(1))})).await;
    assert_eq!(matched.status(), StatusCode::OK);
    assert_eq!(
        store.get_state("rec-1").unwrap().1["reconciliationDecisions"][0]["action"],
        "match"
    );
    assert!(store
        .get_doc("aliases")
        .unwrap()
        .1
        .as_array()
        .unwrap()
        .iter()
        .any(|a| a["zoomName"] == "New Nick" && a["personId"] == 1));
    let guest=post_decision(&api,json!({"revision":1,"aliasesRevision":2,"value":store.get_state("rec-1").unwrap().1,"decision":decision("d2","Guest Nick","guest",None)})).await;
    assert_eq!(guest.status(), StatusCode::OK);
    assert!(!store
        .get_doc("aliases")
        .unwrap()
        .1
        .as_array()
        .unwrap()
        .iter()
        .any(|a| a["zoomName"] == "Guest Nick"));
    let split=post_decision(&api,json!({"revision":2,"aliasesRevision":3,"value":store.get_state("rec-1").unwrap().1,"decision":decision("d3","Shared Nick","split",None)})).await;
    assert_eq!(split.status(), StatusCode::OK);
    assert!(!store
        .get_doc("aliases")
        .unwrap()
        .1
        .as_array()
        .unwrap()
        .iter()
        .any(|a| a["zoomName"] == "Shared Nick"));
    let revert=post_decision(&api,json!({"revision":3,"aliasesRevision":4,"value":store.get_state("rec-1").unwrap().1,"revertId":"d1"})).await;
    assert_eq!(revert.status(), StatusCode::OK);
    let stored = store.get_state("rec-1").unwrap().1;
    assert!(!stored["reconciliationDecisions"]
        .as_array()
        .unwrap()
        .iter()
        .any(|d| d["id"] == "d1"));
    assert!(
        store
            .get_doc("aliases")
            .unwrap()
            .1
            .as_array()
            .unwrap()
            .iter()
            .any(|a| a["zoomName"] == "New Nick"),
        "revert leaves aliases in place"
    );
    let stale=post_decision(&api,json!({"revision":0,"aliasesRevision":4,"value":state,"decision":decision("d4","Other Nick","guest",None)})).await;
    assert_eq!(stale.status(), StatusCode::CONFLICT);
    let _ = matched.into_body().collect().await.unwrap();
}

#[test]
fn imported_attendflow_session_keeps_derived_rows_and_marks_read_only_source() {
    let bundle = json!({"version":3,"session":{"sessionId":"af-1","metadata":{"meetingId":"123456","meetingTopic":"Example","startedAt":1700000000000_u64},"derivedRows":[{"zoomName":"Ada","currentStatus":"present"}]}});
    let imported = normalize_imported_record(&bundle, 0).unwrap();
    assert_eq!(imported["source"], "imported");
    assert_eq!(imported["meeting"]["source"], "imported");
    assert_eq!(imported["record"]["rows"][0]["zoomName"], "Ada");
}

#[test]
fn exported_iso_session_start_and_end_times_import_as_milliseconds() {
    let bundle = json!({"version":3,"exportedAt":"2026-11-17T00:00:00Z","session":{"sessionId":"exported-1","meetingId":"123","meetingTopic":"Example","startedAt":"2026-11-17T00:00:01.000Z","endedAt":"2026-11-17T00:01:01.000Z","derivedRows":[]}});
    let imported = normalize_imported_record(&bundle, 0).unwrap();
    assert_eq!(imported["meeting"]["startedAt"], 1_794_873_601_000_u64);
    assert_eq!(imported["meeting"]["endedAt"], 1_794_873_661_000_u64);
}

#[test]
fn profile_validation_rejects_bad_thresholds_and_default_removal() {
    let store = Arc::new(
        Store::open(std::env::temp_dir().join(format!("zc-profile-validation-{}.db", now())))
            .unwrap(),
    );
    let factory = json!([{"id":"default-all","name":"All participants","includedSubgroups":[],"lateAfterMinutes":10,"returnWindowMinutes":8,"meetingIds":[],"topicKeywords":[],"groupSortOrder":[],"active":true}]);
    store
        .put_doc("profiles", 0, &factory, now())
        .unwrap()
        .unwrap();
    let app = App {
            proof: Default::default(),
        tx: broadcast::channel(2).0,
        tracker: Arc::new(Mutex::new(Tracker::default())),
        session: Arc::new(Mutex::new(None)),
        shutdown: Arc::new(AtomicBool::new(false)),
        port: 47812,
        allowed: vec![],
        ui: None,
        log_dir: std::env::temp_dir(),
        store,
        provider: Arc::new(StubRecordProvider),
        record_updates: Arc::new(Mutex::new(Default::default())),
        link: Default::default(),
    };
    assert!(validate_config(&app, "profiles", &json!([]))
        .unwrap()
        .contains("required"));
    let mut renamed = factory.clone();
    renamed[0]["name"] = json!("Renamed");
    assert!(validate_config(&app, "profiles", &renamed)
        .unwrap()
        .contains("name is locked"));
    let mut threshold = factory;
    threshold[0]["lateAfterMinutes"] = json!(0);
    assert!(validate_config(&app, "profiles", &threshold)
        .unwrap()
        .contains("positive integer"));
}

#[tokio::test]
async fn example_data_conflict_aborts_all_three_config_documents() {
    let store = Arc::new(
        Store::open(std::env::temp_dir().join(format!("zc-example-conflict-{}.db", now())))
            .unwrap(),
    );
    let original = json!([{"personId":1,"canonicalName":"Existing"}]);
    store
        .put_doc("roster", 0, &original, now())
        .unwrap()
        .unwrap();
    let app = App {
            proof: Default::default(),
        tx: broadcast::channel(2).0,
        tracker: Arc::new(Mutex::new(Tracker::default())),
        session: Arc::new(Mutex::new(None)),
        shutdown: Arc::new(AtomicBool::new(false)),
        port: 47812,
        allowed: vec![],
        ui: None,
        log_dir: std::env::temp_dir(),
        store: store.clone(),
        provider: Arc::new(StubRecordProvider),
        record_updates: Arc::new(Mutex::new(Default::default())),
        link: Default::default(),
    };
    let body = json!({"roster":[{"personId":2,"canonicalName":"Existing"}],"aliases":[{"zoomName":"Alias","personId":2}],"profiles":[{"id":"example-one","name":"Example"}]});
    let response = api_example_data_commit(State(app), HeaderMap::new(), Json(body)).await;
    assert_eq!(response.status(), StatusCode::CONFLICT);
    assert_eq!(store.get_doc("roster").unwrap().1, original);
    assert_eq!(store.get_doc("aliases").unwrap().1, json!([]));
    assert_eq!(store.get_doc("profiles").unwrap().1, json!([]));
}

#[tokio::test]
async fn profile_json_import_preview_and_commit_upsert_by_id() {
    use http_body_util::BodyExt;
    use tower::ServiceExt;
    let store = Arc::new(
        Store::open(std::env::temp_dir().join(format!("zc-profile-import-{}.db", now()))).unwrap(),
    );
    let factory = json!([{"id":"default-all","name":"All participants","includedSubgroups":[],"lateAfterMinutes":10,"returnWindowMinutes":8,"meetingIds":[],"topicKeywords":[],"groupSortOrder":[],"active":true}]);
    store
        .put_doc("profiles", 0, &factory, now())
        .unwrap()
        .unwrap();
    let app = App {
            proof: Default::default(),
        tx: broadcast::channel(2).0,
        tracker: Arc::new(Mutex::new(Tracker::default())),
        session: Arc::new(Mutex::new(None)),
        shutdown: Arc::new(AtomicBool::new(false)),
        port: 47812,
        allowed: vec![],
        ui: None,
        log_dir: std::env::temp_dir(),
        store: store.clone(),
        provider: Arc::new(StubRecordProvider),
        record_updates: Arc::new(Mutex::new(Default::default())),
        link: Default::default(),
    };
    let api = Router::new()
        .route(
            "/api/profiles/import/preview",
            post(api_profiles_import_preview),
        )
        .route(
            "/api/profiles/import/commit",
            post(api_profiles_import_commit),
        )
        .with_state(app);
    let incoming = json!({"profiles":[{"id":"p1","name":"Profile one","description":"x","includedSubgroups":["Team-*"],"lateAfterMinutes":5,"returnWindowMinutes":6,"meetingIds":[],"topicKeywords":[],"groupSortOrder":[],"active":true,"blacklist":["ignored"]}]});
    let req = axum::http::Request::builder()
        .method("POST")
        .uri("/api/profiles/import/preview")
        .header("content-type", "application/json")
        .body(axum::body::Body::from(incoming.to_string()))
        .unwrap();
    let response = api.clone().oneshot(req).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let plan: Value =
        serde_json::from_slice(&response.into_body().collect().await.unwrap().to_bytes()).unwrap();
    assert_eq!(plan["changes"][0]["action"], "add");
    assert!(plan["value"][1]["blacklist"].is_null());
    let req = axum::http::Request::builder()
        .method("POST")
        .uri("/api/profiles/import/commit")
        .header("content-type", "application/json")
        .body(axum::body::Body::from(plan.to_string()))
        .unwrap();
    assert_eq!(api.oneshot(req).await.unwrap().status(), StatusCode::OK);
    assert_eq!(
        store
            .get_doc("profiles")
            .unwrap()
            .1
            .as_array()
            .unwrap()
            .len(),
        2
    );
}

#[tokio::test]
async fn attendflow_record_import_round_trips_rows_and_activity() {
    use http_body_util::BodyExt;
    use tower::ServiceExt;
    let store = Arc::new(
        Store::open(std::env::temp_dir().join(format!("zc-record-import-{}.db", now()))).unwrap(),
    );
    let app = App {
            proof: Default::default(),
        tx: broadcast::channel(2).0,
        tracker: Arc::new(Mutex::new(Tracker::default())),
        session: Arc::new(Mutex::new(None)),
        shutdown: Arc::new(AtomicBool::new(false)),
        port: 47812,
        allowed: vec![],
        ui: None,
        log_dir: std::env::temp_dir(),
        store: store.clone(),
        provider: Arc::new(StubRecordProvider),
        record_updates: Arc::new(Mutex::new(Default::default())),
        link: Default::default(),
    };
    let api = Router::new()
        .route(
            "/api/records/import/preview",
            post(api_records_import_preview),
        )
        .route(
            "/api/records/import/commit",
            post(api_records_import_commit),
        )
        .route("/api/meetings/:id/record", get(api_record))
        .route("/api/meetings/:id/export", get(api_record_export))
        .with_state(app);
    let timestamp = "2026-01-01T10:00:00Z";
    let input = json!({"version":3,"session":{
        "sessionId":"af-session",
        "meetingId":"4321",
        "meetingTopic":"Imported session",
        "startedAt":timestamp,
        "mode":"generic",
        "derivedRows":[{"zoomName":"张伟","currentStatus":"present"}],
        "movementEvents":[{"type":"join","timestamp":timestamp,"participant":{"screenName":"张伟"}}],
        "nameChangeEvents":[{"timestamp":timestamp,"previousScreenName":"张伟","nextScreenName":"李娜"}],
        "raiseHandEntries":[{"timestamp":timestamp,"screenName":"张伟","action":"raise"}],
        "raiseHandCaptures":[{"timestamp":timestamp,"screenNames":["张伟"],"totalCount":1}]
    }});
    let req = axum::http::Request::builder()
        .method("POST")
        .uri("/api/records/import/preview")
        .header("content-type", "application/json")
        .body(axum::body::Body::from(input.to_string()))
        .unwrap();
    let response = api.clone().oneshot(req).await.unwrap();
    let plan: Value =
        serde_json::from_slice(&response.into_body().collect().await.unwrap().to_bytes()).unwrap();
    assert_eq!(plan["plans"][0]["action"], "add");
    let req = axum::http::Request::builder()
        .method("POST")
        .uri("/api/records/import/commit")
        .header("content-type", "application/json")
        .body(axum::body::Body::from(plan.to_string()))
        .unwrap();
    assert_eq!(
        api.clone().oneshot(req).await.unwrap().status(),
        StatusCode::OK
    );
    let id = plan["plans"][0]["value"]["meeting"]["instanceId"]
        .as_str()
        .unwrap();
    assert!(store.meeting(id).unwrap().is_some());
    let req = axum::http::Request::builder()
        .uri(format!("/api/meetings/{id}/record"))
        .body(axum::body::Body::empty())
        .unwrap();
    let response = api.clone().oneshot(req).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let record: Value =
        serde_json::from_slice(&response.into_body().collect().await.unwrap().to_bytes()).unwrap();
    assert_eq!(record["rows"], input["session"]["derivedRows"]);
    assert_eq!(record["mode"], "generic");

    let req = axum::http::Request::builder()
        .uri(format!("/api/meetings/{id}/export?kind=json"))
        .body(axum::body::Body::empty())
        .unwrap();
    let response = api.oneshot(req).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let exported: Value =
        serde_json::from_slice(&response.into_body().collect().await.unwrap().to_bytes()).unwrap();
    for key in ["movementEvents", "nameChangeEvents", "raiseHandEntries", "raiseHandCaptures"] {
        assert_eq!(record[key], input["session"][key], "imported {key}");
        assert_eq!(exported["session"][key], input["session"][key], "exported {key}");
    }
}
#[tokio::test]
async fn zoom_endpoints_report_status_and_reject_foreign_origins() {
    use http_body_util::BodyExt;
    use tower::ServiceExt;
    let store = Arc::new(
        Store::open(std::env::temp_dir().join(format!("zc-zoom-status-{}.db", now()))).unwrap(),
    );
    let app = App {
            proof: Default::default(),
        tx: broadcast::channel(8).0,
        tracker: Arc::new(Mutex::new(Tracker::default())),
        session: Arc::new(Mutex::new(None)),
        shutdown: Arc::new(AtomicBool::new(false)),
        port: 47812,
        allowed: vec![],
        ui: None,
        log_dir: std::env::temp_dir(),
        store,
        provider: Arc::new(StubRecordProvider),
        record_updates: Arc::new(Mutex::new(Default::default())),
        link: Default::default(),
    };
    set_zoom(
        &app,
        ZoomStatus::new(ZoomState::SignedOut, "").with_reason("session_expired"),
    );
    let api = Router::new()
        .route("/api/zoom", get(api_zoom_status))
        .route("/api/zoom/sign-in", post(api_zoom_sign_in))
        .route("/api/zoom/sign-out", post(api_zoom_sign_out))
        .with_state(app.clone());
    let req = |method: &str, uri: &str, origin: Option<&str>| {
        let mut b = axum::http::Request::builder().method(method).uri(uri);
        if let Some(o) = origin {
            b = b.header("origin", o);
        }
        b.body(axum::body::Body::empty()).unwrap()
    };
    let r = api
        .clone()
        .oneshot(req("GET", "/api/zoom", None))
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    let v: Value =
        serde_json::from_slice(&r.into_body().collect().await.unwrap().to_bytes()).unwrap();
    assert_eq!(v["state"], "signed_out");
    assert_eq!(v["reason"], "session_expired");
    // POSTs need this app's Origin: missing or foreign origins never reach the token store.
    for uri in ["/api/zoom/sign-in", "/api/zoom/sign-out"] {
        for origin in [None, Some("https://evil.test")] {
            let r = api.clone().oneshot(req("POST", uri, origin)).await.unwrap();
            assert_eq!(r.status(), StatusCode::FORBIDDEN, "{uri} {origin:?}");
        }
    }
    assert_eq!(app.link.status.lock().unwrap().state, ZoomState::SignedOut);
    assert!(!app.link.sign_out.load(Ordering::SeqCst));
}

#[cfg(test)]
mod proof_route_tests {
    use super::*;
    use http_body_util::BodyExt;
    use tower::ServiceExt;

    fn test_app(tag: &str) -> (App, PathBuf) {
        let root = std::env::temp_dir().join(format!("zc-proof-{tag}-{}", now()));
        let log_dir = root.join("meetings");
        fs::create_dir_all(&log_dir).unwrap();
        let store = Arc::new(Store::open(root.join("db.sqlite")).unwrap());
        store.upsert_meeting(&json!({"instanceId":"pz-1-100","meetingNumber":"1","topic":"T","startedAt":100,"isHost":false}), Some((200, "ended".into())), 1).unwrap();
        let app = App {
            proof: Arc::new(crate::proof_run::ProofShared::default()),
            tx: broadcast::channel(8).0,
            tracker: Arc::new(Mutex::new(Tracker::default())),
            session: Arc::new(Mutex::new(None)),
            shutdown: Arc::new(AtomicBool::new(false)),
            port: 47812,
            allowed: vec![],
            ui: None,
            log_dir,
            store,
            provider: Arc::new(StubRecordProvider),
            record_updates: Arc::new(Mutex::new(Default::default())),
            link: Default::default(),
        };
        (app, root)
    }
    fn router(app: App) -> Router {
        Router::new()
            .route("/api/live/proof", post(api_live_proof))
            .route("/api/meetings/:id/proof/:file", get(api_proof_file))
            .route("/api/records/delete", post(api_delete_records))
            .with_state(app)
    }
    fn get_req(uri: &str) -> axum::http::Request<axum::body::Body> {
        axum::http::Request::builder().uri(uri).body(axum::body::Body::empty()).unwrap()
    }
    fn post_req(uri: &str, body: Value) -> axum::http::Request<axum::body::Body> {
        axum::http::Request::builder().method("POST").uri(uri).header("content-type", "application/json").body(axum::body::Body::from(body.to_string())).unwrap()
    }

    #[test]
    fn proof_file_names_are_strict() {
        assert!(valid_proof_file("page-01-1795440000000.png"));
        assert!(valid_proof_file("page-12-5.png"));
        for bad in ["page-1-5.png", "page-01-.png", "page-01-5.jpg", "../page-01-5.png", "page-01-5.png/..", "page-0a-5.png", "x.png", "page-01-5-6.png"] {
            assert!(!valid_proof_file(bad), "{bad}");
        }
    }
    #[test]
    fn appending_a_capture_keeps_other_state() {
        let state = json!({"mode":"roster","customName":"N","proofCaptures":[{"id":"a"}]});
        let next = append_proof_capture(&state, json!({"id":"b"}));
        assert_eq!(next["mode"], "roster");
        assert_eq!(next["customName"], "N");
        assert_eq!(next["proofCaptures"].as_array().unwrap().len(), 2);
        assert_eq!(append_proof_capture(&Value::Null, json!({"id":"c"}))["proofCaptures"][0]["id"], "c");
    }
    #[test]
    fn capture_errors_map_to_ui_codes() {
        assert_eq!(proof_error("window_minimized: the Zoom meeting window is minimized").0, "window_minimized");
        assert_eq!(proof_error("view_switch_failed: no answer").0, "view_switch_failed");
        assert_eq!(proof_error("something odd").0, "capture_failed");
    }
    #[tokio::test]
    async fn proof_file_route_serves_pngs_only() {
        let (app, root) = test_app("file");
        let dir = proof_dir(&app, "pz-1-100");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("page-01-123.png"), b"\x89PNG fake").unwrap();
        fs::write(root.join("secret.txt"), b"no").unwrap();
        let api = router(app);
        let ok = api.clone().oneshot(get_req("/api/meetings/pz-1-100/proof/page-01-123.png")).await.unwrap();
        assert_eq!(ok.status(), StatusCode::OK);
        assert_eq!(ok.headers()["content-type"], "image/png");
        assert_eq!(&ok.into_body().collect().await.unwrap().to_bytes()[..], b"\x89PNG fake");
        for uri in ["/api/meetings/pz-1-100/proof/..%2F..%2Fsecret.txt", "/api/meetings/pz-1-100/proof/secret.txt", "/api/meetings/pz-1-100/proof/page-02-123.png", "/api/meetings/unknown/proof/page-01-123.png"] {
            assert_eq!(api.clone().oneshot(get_req(uri)).await.unwrap().status(), StatusCode::NOT_FOUND, "{uri}");
        }
        let _ = fs::remove_dir_all(root);
    }
    #[tokio::test]
    async fn deleting_a_record_removes_its_proof_images() {
        let (app, root) = test_app("delete");
        let dir = proof_dir(&app, "pz-1-100");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("page-01-1.png"), b"x").unwrap();
        let res = router(app).oneshot(post_req("/api/records/delete", json!({"instanceIds":["pz-1-100"]}))).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        assert!(!dir.exists());
        let _ = fs::remove_dir_all(root);
    }
    #[tokio::test]
    async fn proof_capture_needs_a_meeting_and_runs_one_at_a_time() {
        let (app, root) = test_app("busy");
        let api = router(app.clone());
        let res = api.clone().oneshot(post_req("/api/live/proof", json!({}))).await.unwrap();
        assert_eq!(res.status(), StatusCode::CONFLICT);
        let body: Value = serde_json::from_slice(&res.into_body().collect().await.unwrap().to_bytes()).unwrap();
        assert_eq!(body["error"], "no_active_meeting");
        app.tracker.lock().unwrap().start("1".into(), "T".into(), 1, 3, None);
        app.proof.busy.store(true, Ordering::SeqCst);
        let res = api.oneshot(post_req("/api/live/proof", json!({}))).await.unwrap();
        let body: Value = serde_json::from_slice(&res.into_body().collect().await.unwrap().to_bytes()).unwrap();
        assert_eq!(body["error"], "busy");
        let _ = fs::remove_dir_all(root);
    }
}
