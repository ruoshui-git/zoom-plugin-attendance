use serde_json::{json, Value};

#[derive(Clone, Debug, PartialEq)]
pub struct Artifact {
    pub filename: String,
    pub content_type: &'static str,
    pub bytes: Vec<u8>,
}

fn csv_escape(value: &str) -> String {
    if value.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", value.replace('"', "\"\""))
    } else {
        value.to_string()
    }
}
fn csv(headers: &[&str], rows: &[Vec<String>]) -> Vec<u8> {
    let mut out = vec![0xef, 0xbb, 0xbf];
    out.extend_from_slice(headers.join(",").as_bytes());
    out.extend_from_slice(b"\r\n");
    for row in rows {
        out.extend_from_slice(
            row.iter()
                .map(|v| csv_escape(v))
                .collect::<Vec<_>>()
                .join(",")
                .as_bytes(),
        );
        out.extend_from_slice(b"\r\n");
    }
    out
}
fn text<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key].as_str().unwrap_or("")
}
fn safe_file_part(value: &str) -> String {
    value.chars().map(|c| if c.is_control() || "<>:\"/\\|?*".contains(c) { '_' } else { c }).collect::<String>().trim().trim_matches('.').chars().take(80).collect()
}
fn number(v: &Value, key: &str) -> f64 {
    v[key].as_f64().unwrap_or(0.0)
}
fn optional_number(v: &Value, key: &str) -> String {
    v[key].as_number().map(ToString::to_string).unwrap_or_default()
}
fn audio_label(row: &Value, en: bool) -> String {
    let media = &row["media"];
    if !media.is_object() { return String::new(); }
    if media["phone"].as_bool().unwrap_or(false) { return if en { "phone" } else { "电话" }.into(); }
    match media["lastAudioType"].as_i64() {
        Some(0) => if en { "no audio" } else { "无音频" }.into(),
        Some(1) => if en { "computer" } else { "电脑" }.into(),
        _ => String::new(),
    }
}
fn bool_text(v: &Value, key: &str, en: bool) -> String {
    if v[key].as_bool().unwrap_or(false) {
        (if en { "Yes" } else { "是" }).into()
    } else {
        String::new()
    }
}
fn timestamp(ms: u64) -> String {
    chrono::DateTime::from_timestamp_millis(ms as i64)
        .map(|d| d.format("%Y%m%d-%H%M%S").to_string())
        .unwrap_or_else(|| "unknown".into())
}
fn tags(row: &Value, en: bool) -> String {
    row["tags"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(|tag| match (tag, en) {
                    ("seen", true) => "Seen",
                    ("seen", false) => "到过",
                    ("full_present", true) => "Full Present",
                    ("full_present", false) => "全程到场",
                    ("late", true) => "Late",
                    ("late", false) => "迟到",
                    ("left_early", true) => "Left Early",
                    ("left_early", false) => "早退",
                    ("returned", true) => "Returned",
                    ("returned", false) => "返回",
                    // AttendFlow attendance-status.ts tag table: missing is "Absent" in en.
                    ("missing", true) => "Absent",
                    ("missing", false) => "缺席",
                    ("ignored", true) => "Ignored",
                    ("ignored", false) => "不计入",
                    ("guest", true) => "Guest",
                    ("guest", false) => "来宾",
                    ("unmatched", true) => "Unmatched",
                    ("unmatched", false) => "未匹配",
                    // Desktop deviation: waited but was never admitted.
                    ("waiting_room_only", true) => "Waiting room only",
                    ("waiting_room_only", false) => "仅等候室",
                    (other, _) => other,
                })
                .collect::<Vec<_>>()
                .join(" | ")
        })
        .unwrap_or_default()
}
fn grade(score: f64, en: bool) -> &'static str {
    if score >= 90.0 {
        if en {
            "Excellent"
        } else {
            "优秀"
        }
    } else if score >= 75.0 {
        if en {
            "Good"
        } else {
            "良好"
        }
    } else if score >= 50.0 {
        if en {
            "Moderate"
        } else {
            "一般"
        }
    } else if score > 0.0 {
        if en {
            "Poor"
        } else {
            "较差"
        }
    } else if en {
        "Absent"
    } else {
        "缺席"
    }
}

pub fn artifacts(
    meeting: &Value,
    record: &Value,
    state: &Value,
    events: &[Value],
    exported_at: &str,
    language: &str,
    kind: &str,
) -> Vec<Artifact> {
    let en = language == "en";
    let id = text(meeting, "instanceId");
    let started_ms = meeting["startedAt"].as_u64().unwrap_or_default();
    let started_at = chrono::DateTime::from_timestamp_millis(started_ms as i64)
        .map(|d| d.to_rfc3339())
        .unwrap_or_default();
    let ended_at = meeting["endedAt"]
        .as_u64()
        .and_then(|ms| chrono::DateTime::from_timestamp_millis(ms as i64).map(|d| d.to_rfc3339()));
    let stamp = timestamp(started_ms);
    let title = state["customName"].as_str().filter(|s| !s.trim().is_empty()).unwrap_or_else(|| meeting["topic"].as_str().unwrap_or("meeting"));
    let title_file = safe_file_part(title);
    let export_id = if title_file.is_empty() { id.to_string() } else { title_file.clone() };
    let activity = |key: &str| record["record"][key].as_array().or_else(|| record[key].as_array());
    let hand_activity = |key: &str| record[key].as_array().or_else(|| state[key].as_array());
    let session = json!({"version":3,"id":null,"sessionId":id,"originSessionKey":id,"sessionRevision":meeting["lastSeq"].as_u64().unwrap_or_default(),"recordSource":if meeting["source"]=="imported" {"main_import"} else {"meeting_live"},"startedAt":started_at,"endedAt":ended_at,"isActive":ended_at.is_none(),"needsExport":false,"mode":record["mode"],"meetingUUID":meeting["instanceId"],"meetingId":meeting["meetingNumber"],"meetingTopic":meeting["topic"],"customName":state["customName"],"privilegeAcquiredAt":started_at,"privilege":record["privilege"],"guessedProfileId":record["record"]["guessedProfileId"],"selectedProfileId":record["record"]["selectedProfileId"],"selectedIncludedSubgroups":record["record"]["selectedIncludedSubgroups"].as_array().cloned().unwrap_or_default(),"selectedGroupSortOrder":record["record"]["selectedGroupSortOrder"],"lateThresholdMinutes":record["record"]["lateAfterMinutes"].as_u64().unwrap_or(10),"returnWindowMinutes":record["record"]["returnWindowMinutes"].as_u64().unwrap_or(8),"sessionParticipants":record["record"]["participants"].as_array().cloned().unwrap_or_default(),"movementEvents":activity("movementEvents").map_or(&[][..], Vec::as_slice),"nameChangeEvents":activity("nameChangeEvents").map_or(&[][..], Vec::as_slice),"latestRoster":record["record"]["latestRoster"].as_array().cloned().unwrap_or_default(),"rosterObservations":record["record"]["rosterObservations"].as_array().cloned().unwrap_or_default(),"manualSnapshots":state["manualSnapshots"].as_array().cloned().unwrap_or_default(),"reconciliationDecisions":state["reconciliationDecisions"].as_array().cloned().unwrap_or_default(),"derivedRows":record["rows"],"exportedAt":exported_at,"raiseHandEntries":hand_activity("raiseHandEntries").cloned().unwrap_or_else(||hand_entries(events)),"raiseHandCaptures":hand_activity("raiseHandCaptures").map_or(&[][..], Vec::as_slice),"lastSubmittedAt":Value::Null,"meeting":meeting,"summary":record["summary"]});
    let mut files = Vec::new();
    if kind == "json" || kind == "all" {
        let content = json!({"version":3,"exportedAt":exported_at,"session":session}).to_string();
        files.push(Artifact {
            filename: format!("session-{stamp}-{export_id}.json"),
            content_type: "application/json; charset=utf-8",
            bytes: content.into_bytes(),
        });
    }
    if kind == "summary" || kind == "all" {
        let headers = if en {
            vec![
                "#",
                "id",
                "canonicalName",
                "zoomName",
                "zoomNameHistory",
                "group",
                "role",
                "statusTags",
                "location",
                "matchStatus",
                "attendanceScore",
                "attendanceGrade",
                "firstJoinAt",
                "lastSeenAt",
                "totalPresenceMinutes",
                "absenceCount",
                "sharedName",
                "notes",
                "waitingRoomMinutes",
                "cameraOnMinutes",
                "cameraOffMinutes",
                "cameraOnPercent",
                "micOpenedCount",
                "micUnmutedMinutes",
                "audio",
            ]
        } else {
            vec![
                "#",
                "固定编号",
                "姓名",
                "Zoom名称",
                "改名历史",
                "组别",
                "角色",
                "状态标签",
                "当前位置",
                "匹配状态",
                "出勤分数",
                "出勤等级",
                "首次进入时间",
                "最后出现时间",
                "累计在线分钟",
                "离开次数",
                "是否疑似共用名称",
                "备注",
                "等候室分钟",
                "开摄像头分钟",
                "关摄像头分钟",
                "开摄像头比例",
                "开麦次数",
                "开麦分钟",
                "音频",
            ]
        };
        let mut rows = record["rows"].as_array().cloned().unwrap_or_default();
        rows.sort_by(|a, b| {
            number(b, "score")
                .total_cmp(&number(a, "score"))
                .then_with(|| text(a, "group").cmp(text(b, "group")))
                .then_with(|| text(a, "pinyin").cmp(text(b, "pinyin")))
                .then_with(|| text(a, "canonicalName").cmp(text(b, "canonicalName")))
                .then_with(|| text(a, "zoomName").cmp(text(b, "zoomName")))
        });
        let data = rows
            .iter()
            .enumerate()
            .map(|(i, r)| {
                vec![
                    (i + 1).to_string(),
                    r["personId"]
                        .as_i64()
                        .map(|x| x.to_string())
                        .unwrap_or_default(),
                    text(r, "canonicalName").into(),
                    text(r, "zoomName").into(),
                    r["zoomNames"]
                        .as_array()
                        .map(|a| {
                            a.iter()
                                .filter_map(Value::as_str)
                                .collect::<Vec<_>>()
                                .join("; ")
                        })
                        .unwrap_or_default(),
                    text(r, "group").into(),
                    text(r, "role").into(),
                    tags(r, en),
                    text(r, "currentLocation").into(),
                    text(r, "matchStatus").into(),
                    format!("{:.0}", number(r, "score")),
                    grade(number(r, "score"), en).into(),
                    text(r, "firstJoinAt").into(),
                    text(r, "lastSeenAt").into(),
                    format!("{:.2}", number(r, "totalPresenceMinutes")),
                    r["absenceCount"].as_u64().unwrap_or_default().to_string(),
                    bool_text(r, "sharedName", en),
                    text(r, "notes").into(),
                    format!("{:.2}", number(r, "waitingRoomMinutes")),
                    optional_number(r, "cameraOnMinutes"),
                    optional_number(r, "cameraOffMinutes"),
                    optional_number(r, "cameraOnPercent"),
                    optional_number(&r["media"], "unmuteCount"),
                    optional_number(r, "unmutedMinutes"),
                    audio_label(r, en),
                ]
            })
            .collect::<Vec<_>>();
        files.push(Artifact {
            filename: format!("session-{stamp}-{export_id}.csv"),
            content_type: "text/csv; charset=utf-8",
            bytes: csv(&headers, &data),
        });
    }
    if kind == "manual" || kind == "all" {
        let headers = if en {
            vec![
                "manualAttendanceRecordedAt",
                "zoomName",
                "participantUUID",
                "location",
                "matchedPersonId",
                "matchedCanonicalName",
                "matchStatus",
                "cameraOn",
            ]
        } else {
            vec![
                "手动考勤时间",
                "Zoom名称",
                "参与者标识",
                "位置",
                "匹配固定编号",
                "匹配姓名",
                "匹配状态",
                "摄像头",
            ]
        };
        let data = state["manualSnapshots"]
            .as_array()
            .into_iter()
            .flatten()
            .flat_map(|s| {
                s["participants"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(move |p| {
                        vec![
                            text(s, "timestamp").into(),
                            text(p, "screenName").into(),
                            text(p, "participantUUID").into(),
                            text(p, "location").into(),
                            p["matchedPersonId"]
                                .as_i64()
                                .map(|n| n.to_string())
                                .unwrap_or_default(),
                            text(p, "matchedCanonicalName").into(),
                            text(p, "matchStatus").into(),
                            p["videoOn"].as_bool().map(|on| if en { if on { "on" } else { "off" } } else if on { "开" } else { "关" }).unwrap_or("").into(),
                        ]
                    })
            })
            .collect::<Vec<_>>();
        files.push(Artifact {
            filename: format!("session-manual-attendance-records-{stamp}-{id}.csv"),
            content_type: "text/csv; charset=utf-8",
            bytes: csv(&headers, &data),
        });
    }
    files
}

pub fn hand_entries(events: &[Value]) -> Vec<Value> {
    let mut names = std::collections::HashMap::<String, String>::new();
    let mut raised = std::collections::HashMap::<String, bool>::new();
    let mut entries = Vec::new();
    for event in events {
        if event["kind"] == "users" {
            for user in event["users"].as_array().into_iter().flatten() {
                let id = user["userId"].to_string().trim_matches('"').to_owned();
                if let Some(name) = user["name"].as_str() {
                    names.insert(id.clone(), name.to_owned());
                }
                if user["raisedHand"].as_bool().unwrap_or(false)
                    && !raised.get(&id).copied().unwrap_or(false)
                {
                    raised.insert(id.clone(), true);
                    entries.push(hand_entry(
                        event,
                        &id,
                        names.get(&id).map(String::as_str).unwrap_or("Unknown"),
                        true,
                    ));
                }
            }
        } else if event["kind"] == "hand" {
            let id = event["userId"].to_string().trim_matches('"').to_owned();
            let is_raised = event["raised"].as_bool().unwrap_or(false);
            if raised.get(&id).copied() != Some(is_raised) {
                raised.insert(id.clone(), is_raised);
                entries.push(hand_entry(
                    event,
                    &id,
                    names.get(&id).map(String::as_str).unwrap_or("Unknown"),
                    is_raised,
                ));
            }
        }
    }
    entries
}
fn hand_entry(event: &Value, id: &str, name: &str, raised: bool) -> Value {
    let at = event["at"].as_u64().unwrap_or_default();
    let timestamp = chrono::DateTime::from_timestamp_millis(at as i64)
        .map(|d| d.to_rfc3339())
        .unwrap_or_default();
    json!({"id":format!("{}-{id}",event["seq"]),"participantUUID":id,"screenName":name,"timestamp":timestamp,"action":if raised {"raise"} else {"lower"},"sequence":event["seq"],"receivedAt":at})
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn csv_headers_bom_score_grade_and_order() {
        let m = json!({"instanceId":"id","startedAt":0});
        let r = json!({"rows":[{"zoomName":"B","group":"z","score":50,"totalPresenceMinutes":5},{"zoomName":"A","group":"a","score":90,"totalPresenceMinutes":9}]});
        let f = artifacts(&m, &r, &json!({}), &[], "now", "en", "summary").remove(0);
        assert_eq!(&f.bytes[..3], &[0xef, 0xbb, 0xbf]);
        let s = String::from_utf8(f.bytes[3..].to_vec()).unwrap();
        assert!(s.starts_with("#,id,canonicalName,zoomName,zoomNameHistory,group,role,statusTags,location,matchStatus,attendanceScore,attendanceGrade,firstJoinAt,lastSeenAt,totalPresenceMinutes,absenceCount,sharedName,notes,waitingRoomMinutes,cameraOnMinutes,cameraOffMinutes,cameraOnPercent,micOpenedCount,micUnmutedMinutes,audio\r\n"));
        assert!(s.find("Excellent").unwrap() < s.find("Moderate").unwrap());
        assert!(s.find(",A,").unwrap() < s.find(",B,").unwrap());
    }
    #[test]
    fn chinese_headers_and_manual_csv_are_bom_prefixed() {
        let m = json!({"instanceId":"id","startedAt":0});
        let summary = artifacts(
            &m,
            &json!({"rows":[]}),
            &json!({}),
            &[],
            "x",
            "zh-CN",
            "summary",
        )
        .remove(0);
        assert_eq!(&summary.bytes[..3], &[0xef, 0xbb, 0xbf]);
        let summary_text = String::from_utf8(summary.bytes[3..].to_vec()).unwrap();
        assert!(summary_text.starts_with("#,固定编号,姓名,Zoom名称,改名历史,组别,角色,状态标签,当前位置,匹配状态,出勤分数,出勤等级,首次进入时间,最后出现时间,累计在线分钟,离开次数,是否疑似共用名称,备注,等候室分钟,开摄像头分钟,关摄像头分钟,开摄像头比例,开麦次数,开麦分钟,音频\r\n"));
        let f=artifacts(&m,&json!({}),&json!({"manualSnapshots":[{"timestamp":"t","participants":[{"screenName":"Ada","participantUUID":"u","location":"meeting","matchStatus":"matched"}]}]}),&[],"x","zh-CN","manual").remove(0);
        assert_eq!(&f.bytes[..3], &[0xef, 0xbb, 0xbf]);
        let s = String::from_utf8(f.bytes).unwrap();
        assert!(s.starts_with(
            "\u{feff}手动考勤时间,Zoom名称,参与者标识,位置,匹配固定编号,匹配姓名,匹配状态,摄像头\r\n"
        ));
        assert!(s.contains("Ada"));
    }
    #[test]
    fn attendance_csv_has_camera_and_mic_columns() {
        let meeting = json!({"instanceId":"id","startedAt":0});
        let record = json!({"rows":[
            {"zoomName":"A","media":{"unmuteCount":3,"lastAudioType":1,"phone":false},"cameraOnMinutes":4,"cameraOffMinutes":2,"cameraOnPercent":66,"unmutedMinutes":5},
            {"zoomName":"B"}
        ]});
        for (lang, audio) in [("en", "computer"), ("zh-CN", "电脑")] {
            let out=artifacts(&meeting,&record,&json!({}),&[],"x",lang,"summary").remove(0);
            let s=String::from_utf8(out.bytes[3..].to_vec()).unwrap();
            let filled=s.lines().find(|l|l.contains(",A,")).unwrap();
            assert!(filled.ends_with(&format!(",4,2,66,3,5,{audio}")));
            let empty=s.lines().find(|l|l.contains(",B,")).unwrap();
            assert!(empty.ends_with(",,,,,,"));
        }
    }
    #[test]
    fn manual_csv_has_camera_column() {
        let meeting=json!({"instanceId":"id","startedAt":0});
        let state=json!({"manualSnapshots":[{"participants":[{"screenName":"A","videoOn":true},{"screenName":"B","videoOn":false},{"screenName":"C"}]}]});
        for (lang, yes, no) in [("en","on","off"),("zh-CN","开","关")] {
            let s=String::from_utf8(artifacts(&meeting,&json!({}),&state,&[],"x",lang,"manual")[0].bytes.clone()).unwrap();
            assert!(s.contains(&format!("A,,,,,,{yes}")));
            assert!(s.contains(&format!("B,,,,,,{no}")));
            assert!(s.contains("C,,,,,,\r\n"));
        }
    }
    #[test]
    fn json_bundle_shape() {
        let fs = artifacts(
            &json!({"instanceId":"i","startedAt":0}),
            &json!({"rows":[]}),
            &json!({}),
            &[],
            "stamp",
            "en",
            "json",
        );
        let v: Value = serde_json::from_slice(&fs[0].bytes).unwrap();
        assert_eq!(v["version"], 3);
        assert_eq!(v["exportedAt"], "stamp");
        assert!(v["session"].is_object());
        assert_eq!(v["session"]["sessionId"], "i");
        assert_eq!(v["session"]["needsExport"], false);
        assert!(v["session"]["startedAt"]
            .as_str()
            .unwrap()
            .starts_with("1970-"));
    }
    #[test]
    fn hand_log_deduplicates_repeated_events_and_keeps_startup_raises() {
        let entries = hand_entries(&[
            json!({"kind":"users","seq":1,"at":10,"users":[{"userId":7,"name":"Ada","raisedHand":true}]}),
            json!({"kind":"hand","seq":2,"at":11,"userId":7,"raised":true}),
            json!({"kind":"hand","seq":3,"at":12,"userId":7,"raised":false}),
        ]);
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0]["action"], "raise");
        assert_eq!(entries[0]["screenName"], "Ada");
        assert_eq!(entries[1]["action"], "lower");
    }
}

#[cfg(test)]
mod tag_label_tests {
    use super::tags;
    use serde_json::json;

    #[test]
    fn custom_name_in_session_export() {
        let meeting = json!({"instanceId":"m-1","meetingNumber":"1","topic":"Default","startedAt":1});
        let state = json!({"customName":"Named session"});
        let artifacts = super::artifacts(&meeting, &json!({"rows":[]}), &state, &[], "now", "en", "json");
        let bundle: serde_json::Value = serde_json::from_slice(&artifacts[0].bytes).unwrap();
        assert_eq!(bundle["session"]["customName"], "Named session");
        assert!(artifacts[0].filename.contains("Named session"));
    }

    #[test]
    fn tag_labels_match_attendflow_table() {
        let all = json!({"tags":["seen","full_present","late","returned","left_early","missing","ignored","guest","unmatched","waiting_room_only"]});
        assert_eq!(
            tags(&all, true),
            "Seen | Full Present | Late | Returned | Left Early | Absent | Ignored | Guest | Unmatched | Waiting room only"
        );
        assert_eq!(
            tags(&all, false),
            "到过 | 全程到场 | 迟到 | 返回 | 早退 | 缺席 | 不计入 | 来宾 | 未匹配 | 仅等候室"
        );
    }
}
