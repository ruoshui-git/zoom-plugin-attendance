"""Demo data for Marketplace gallery screenshots (all names fictional).

Usage: python -I gen_gallery.py <LOCALAPPDATA-root>
Writes <root>/AttendFlowDesktop/meetings/*.jsonl (+ current.json for the live class),
<root>/config.json (roster/aliases/profiles) and <root>/states.json ({instanceId: mode}).
"""
import json, os, random, sys, time

random.seed(11)
root = sys.argv[1]
mdir = os.path.join(root, "AttendFlowDesktop", "meetings")
os.makedirs(mdir, exist_ok=True)

NOW = int(time.time() * 1000)
MIN = 60_000
DAY = 86_400_000
NUMBER = "84512379061"
TOPIC = "Biology 101 · Section A"

STUDENTS = [
    ("Amara Okafor", "Lab A"), ("Liam Chen", "Lab A"), ("Sofia Rossi", "Lab A"), ("Mateo García", "Lab A"),
    ("Priya Natarajan", "Lab A"), ("Noah Williams", "Lab A"), ("Hana Kobayashi", "Lab A"), ("Ethan Brooks", "Lab A"),
    ("Zara Ahmed", "Lab B"), ("Lucas Martin", "Lab B"), ("Maya Patel", "Lab B"), ("Oliver Nguyen", "Lab B"),
    ("Chloé Dubois", "Lab B"), ("Daniel Kim", "Lab B"), ("Aisha Bello", "Lab B"), ("Jonah Weiss", "Lab B"),
    ("Elena Petrova", "Lab C"), ("Samuel Mensah", "Lab C"), ("Isabella Costa", "Lab C"), ("Ryan O'Connor", "Lab C"),
    ("Mei Lin", "Lab C"), ("Arjun Rao", "Lab C"), ("Grace Thompson", "Lab C"), ("Tomás Silva", "Lab C"),
]
roster = [{"personId": i + 1, "canonicalName": n, "pinyin": n.lower(), "group": g, "active": True}
          for i, (n, g) in enumerate(STUDENTS)]
pid = {n: i + 1 for i, (n, _) in enumerate(STUDENTS)}
# Zoom display names that differ from the roster; aliases remember the match.
ZOOM_NAME = {"Liam Chen": "Liam's iPhone", "Sofia Rossi": "sofia r.", "Priya Natarajan": "Priya N",
             "Daniel Kim": "DK (Daniel)", "Mei Lin": "林美 Mei"}
aliases = [{"id": k + 1, "zoomName": z, "personId": pid[n], "notes": ""} for k, (n, z) in enumerate(ZOOM_NAME.items())
           if n != "Daniel Kim"]  # Daniel stays unmatched in the live view to show suggestions
profiles = [{
    "id": "bio-101", "name": "Biology 101", "description": "Mon/Wed lectures", "includedSubgroups": ["Lab A", "Lab B", "Lab C"],
    "lateAfterMinutes": 10, "returnWindowMinutes": 8, "meetingIds": [NUMBER], "topicKeywords": ["Biology 101"],
    "groupSortOrder": ["Lab A", "Lab B", "Lab C"], "active": True, "isDefault": False,
}]
states = {}


class Meeting:
    def __init__(self, number, topic, start):
        self.number, self.topic, self.start = number, topic, start
        self.iid = f"pz-{number}-{start}"
        self.seq = 0
        self.lines = []
        self.users = {}
        host = self.user(16778240, "Dr. Laura Bennett", host=True, myself=True, video=True, muted=False)
        meeting = {"instanceId": self.iid, "isHost": True, "meetingNumber": number, "meetingType": 2, "myself": host,
                   "startedAt": start, "status": 3, "statusName": "MEETING_STATUS_INMEETING", "topic": topic}
        self.emit(start, "instance_started", meeting=meeting)
        self.users[host["userId"]] = host
        self.emit(start + 2, "users", action="sync_all", source="snapshot", users=[dict(host)])

    def emit(self, at, kind, **kw):
        self.seq += 1
        self.lines.append({"at": at, "instanceId": self.iid, "kind": kind, "seq": self.seq, "type": "event", **kw})

    @staticmethod
    def user(uid, name, host=False, myself=False, video=False, muted=True, audio_type=1):
        return {"userId": uid, "name": name, "host": host, "myself": myself, "waitingRoom": False, "audioMuted": muted,
                "videoOn": video, "audioType": audio_type, "raisedHand": False, "talking": False, "spotlighted": False}

    def add(self, at, uid, name, **kw):
        u = self.user(uid, name, **kw)
        self.users[uid] = u
        self.emit(at, "users", action="add", users=[dict(u)])

    def left(self, at, uid):
        u = self.users.pop(uid, None)
        if u:
            self.emit(at, "users", action="left", users=[u])

    def update(self, at, uid, **changes):
        u = self.users[uid]
        u.update(changes)
        self.emit(at, "users", action="update", users=[dict(u)])

    def end(self, at):
        self.emit(at, "meeting_status", status=4, statusName="MEETING_STATUS_DISCONNECTING")
        self.emit(at, "instance_ended", reason="left")

    def write(self):
        self.lines.sort(key=lambda l: (l["at"], l["seq"]))
        for i, l in enumerate(self.lines, 1):
            l["seq"] = i
        with open(os.path.join(mdir, self.iid + ".jsonl"), "w", encoding="utf-8") as f:
            for l in self.lines:
                f.write(json.dumps(l, ensure_ascii=False) + "\n")
        return self


def lecture(start, minutes, *, live=False, absent=(), late=(), left_early=None, away=None, hand=None, yes_all=False):
    m = Meeting(NUMBER, TOPIC, start)
    end_at = start + minutes * MIN
    uids = {}
    for k, (name, _) in enumerate(STUDENTS):
        if name in absent:
            continue
        uid = 101 + k
        uids[name] = uid
        join = start + (random.randint(12, 16) * MIN if name in late else random.randint(0, 3) * MIN + random.randint(5, 50) * 1000)
        video = k % 5 != 3
        m.add(join, uid, ZOOM_NAME.get(name, name), video=video, audio_type=2 if name == "Tomás Silva" else 1)
        # a few unmutes to speak
        for _ in range(random.randint(0, 3)):
            t = join + random.randint(3, max(4, minutes - 6)) * MIN
            if t < min(end_at, NOW) - MIN:
                m.update(t, uid, audioMuted=False)
                m.update(t + random.randint(20, 90) * 1000, uid, audioMuted=True)
        if k % 7 == 2 and video:  # camera off for a while
            t = join + random.randint(8, 20) * MIN
            if t < NOW - 3 * MIN:
                m.update(t, uid, videoOn=False)
                m.update(t + 4 * MIN, uid, videoOn=True)
    left_early, away, hand = left_early or {}, away or {}, hand or {}
    for name, (out, back) in away.items():
        uid = uids[name]
        m.left(start + out * MIN, uid)
        if back is not None:
            m.add(start + back * MIN, uid, ZOOM_NAME.get(name, name), video=True)
    for name, at in left_early.items():
        m.left(start + at * MIN, uids[name])
    for name, at in hand.items():
        m.emit(start + at * MIN, "hand", userId=uids[name], raised=True)
        if not live:
            m.emit(start + at * MIN + 70_000, "hand", userId=uids[name], raised=False)
    # reactions and a "Yes" check-in
    t0 = start + 20 * MIN
    for name, uid in uids.items():
        if uid not in m.users:
            continue
        if yes_all or random.random() < 0.7:
            m.emit(t0 + random.randint(2, 40) * 1000, "feedback", userId=uid, type=2)
        if random.random() < 0.35:
            m.emit(t0 + random.randint(5, 15) * MIN, "reaction", userId=uid, type=random.choice([1, 2, 2, 3, 6]))
    if live:
        for uid in list(m.users):
            if uid != 16778240 and m.users[uid].get("raisedHand") is False and any(
                    l["kind"] == "hand" and l.get("userId") == uid for l in m.lines):
                m.users[uid]["raisedHand"] = True
    else:
        m.end(end_at)
    return m.write()


# Past lectures (Mon/Wed), ended, roster mode.
for w in range(6, 0, -1):
    for dow, offset in (("Mon", 0), ("Wed", 2)):
        start = NOW - (w * 7 - offset) * DAY - 34 * MIN
        if start > NOW - DAY:
            continue
        pool = [n for n, _ in STUDENTS]
        absent = set(random.sample(pool, random.randint(0, 3)))
        late = set(random.sample([n for n in pool if n not in absent], random.randint(1, 3)))
        m = lecture(start, 75, absent=absent, late=late,
                    left_early={random.choice([n for n in pool if n not in absent]): 60} if w % 2 else {},
                    hand={random.choice([n for n in pool if n not in absent]): 30})
        states[m.iid] = "roster"

# Live lecture: started 34 minutes ago.
live = lecture(NOW - 34 * MIN, 34, live=True,
               absent={"Jonah Weiss", "Ryan O'Connor", "Grace Thompson"},
               late={"Lucas Martin", "Isabella Costa"},
               away={"Hana Kobayashi": (17, 22), "Ethan Brooks": (26, None)},
               hand={"Maya Patel": 32}, yes_all=False)
states[live.iid] = "roster"
with open(os.path.join(mdir, "current.json"), "w") as f:
    json.dump({"instanceId": live.iid, "meetingNumber": live.number, "startedAt": live.start, "lastSeq": live.seq,
               "lastSeenAt": NOW}, f)

with open(os.path.join(root, "config.json"), "w", encoding="utf-8") as f:
    json.dump({"roster": roster, "aliases": aliases, "profiles": profiles}, f, ensure_ascii=False)
with open(os.path.join(root, "states.json"), "w") as f:
    json.dump(states, f)
print("meetings:", len([x for x in os.listdir(mdir) if x.endswith(".jsonl")]), "live:", live.iid)
