use super::{
    api_record, api_record_export, backup_routes, call_json, config_routes, deletion_test_app,
    migrate_groups, record_config, App,
};
use attend_store::Store;
use axum::{body::Body, http::Request, http::StatusCode, Router};
use http_body_util::BodyExt;
use serde_json::{json, Value};
use std::sync::Arc;
use tokio::sync::broadcast::error::TryRecvError;
use tower::ServiceExt;

const GROUPS: &str = "/api/config/groups";
const RENAME: &str = "/api/groups/rename";
const DELETE: &str = "/api/groups/delete";
const CSV_PREVIEW: &str = "/api/config/groups/import/preview";
const CSV_COMMIT: &str = "/api/config/groups/import/commit";
const ROSTER_CSV_PREVIEW: &str = "/api/config/roster/import/preview";
const ROSTER_CSV_COMMIT: &str = "/api/config/roster/import/commit";
const PRESET: &str = "/api/import/attendflow-backup";
const PRESET_PREVIEW: &str = "/api/import/attendflow-backup/preview";

fn api(app: &App) -> Router {
    config_routes()
        .merge(backup_routes())
        .with_state(app.clone())
}

fn put(store: &Store, key: &str, value: &Value) {
    let (revision, _) = store.get_doc(key).unwrap();
    store.put_doc(key, revision, value, 1).unwrap().unwrap();
}

fn docs(store: &Store) -> [(u64, Value); 3] {
    store.get_docs(["groups", "roster", "profiles"]).unwrap()
}

fn revisions(store: &Store) -> Value {
    let [(groups, _), (roster, _), (profiles, _)] = docs(store);
    json!({"groups":groups,"roster":roster,"profiles":profiles})
}

fn profile(id: &str, name: &str, included: Value, order: Value) -> Value {
    json!({"id":id,"name":name,"includedSubgroups":included,"groupSortOrder":order,
        "lateAfterMinutes":10,"returnWindowMinutes":8,"meetingIds":[],"topicKeywords":[]})
}

#[tokio::test]
async fn startup_and_group_put_keep_legacy_identities_and_enforce_edit_rules() {
    let (app, _) = deletion_test_app("rg-migration");
    let roster = json!([
        {"personId":1,"canonicalName":"First","group":" Team "},
        {"personId":2,"canonicalName":"Second","group":"team"},
        {"personId":3,"canonicalName":"Third","group":"旧，组"},
        {"personId":4,"canonicalName":"Fourth","group":"未分组"},
        {"personId":5,"canonicalName":"Fifth","group":"__UNGROUPED__"},
        {"personId":6,"canonicalName":"Sixth","group":"  "},
        {"personId":7,"canonicalName":"Seventh","group":"LEG*ACY"}
    ]);
    let profiles = json!([profile(
        "p",
        "Profile",
        json!(["Only", "TEAM*", "__UNGROUPED__"]),
        json!(["Order"])
    )]);
    put(&app.store, "roster", &roster);
    put(&app.store, "profiles", &profiles);
    put(
        &app.store,
        "groups",
        &json!([{"code":" Team ","name":"Kept"}]),
    );
    migrate_groups(&app.store).unwrap();
    let migrated = docs(&app.store);
    migrate_groups(&app.store).unwrap();
    assert_eq!(docs(&app.store), migrated);
    assert_eq!(migrated[1].1, roster);
    assert_eq!(migrated[2].1, profiles);
    let api = api(&app);
    let mut subscriber = app.tx.subscribe();
    let (status, fetched) = call_json(&api, "GET", GROUPS, Value::Null).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(subscriber.try_recv(), Err(TryRecvError::Empty));
    assert_eq!(
        fetched["value"],
        json!([
            {"code":" Team ","name":"Kept"},{"code":"team","name":""},
            {"code":"旧，组","name":""},{"code":"未分组","name":""},
            {"code":"LEG*ACY","name":""},{"code":"Only","name":""},{"code":"Order","name":""}
        ])
    );
    let mut updated = fetched["value"].clone();
    updated[0] = json!({"code":"Team","name":"  Updated  "});
    updated
        .as_array_mut()
        .unwrap()
        .push(json!({"code":" 新组 ","name":" 新的名称 "}));
    let (status, result) = call_json(
        &api,
        "PUT",
        GROUPS,
        json!({"revision":fetched["revision"],"value":updated}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        subscriber.try_recv().unwrap(),
        json!({"type":"config_changed"})
    );
    assert_eq!(
        result["value"][0],
        json!({"code":" Team ","name":"Updated"})
    );
    assert_eq!(result["value"][7], json!({"code":"新组","name":"新的名称"}));
    let saved = docs(&app.store);
    for (code, name, expected) in [
        ("TEAM", "X", StatusCode::CONFLICT),
        ("A;B", "X", StatusCode::BAD_REQUEST),
        ("New", "bad\nname", StatusCode::BAD_REQUEST),
        (" Team", "Duplicate", StatusCode::BAD_REQUEST),
    ] {
        let mut invalid = result["value"].clone();
        invalid
            .as_array_mut()
            .unwrap()
            .push(json!({"code":code,"name":name}));
        assert_eq!(
            call_json(
                &api,
                "PUT",
                GROUPS,
                json!({"revision":result["revision"],"value":invalid})
            )
            .await
            .0,
            expected
        );
    }
    let mut removed = result["value"].clone();
    removed.as_array_mut().unwrap().remove(0);
    assert_eq!(
        call_json(
            &api,
            "PUT",
            GROUPS,
            json!({"revision":result["revision"],"value":removed})
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        call_json(&api, "PUT", GROUPS, fetched).await.0,
        StatusCode::CONFLICT
    );
    assert_eq!(docs(&app.store), saved);
    assert_eq!(subscriber.try_recv(), Err(TryRecvError::Empty));
}

#[tokio::test]
async fn rename_and_delete_use_trimmed_exact_identity_and_refuse_widening() {
    let (app, _) = deletion_test_app("rg-cascades");
    put(
        &app.store,
        "roster",
        &json!([
            {"personId":1,"canonicalName":"First","group":" A ","legacy":true},
            {"personId":2,"canonicalName":"Second","group":"B"}
        ]),
    );
    let mut named = profile(
        "p",
        "Only A",
        json!([" A ", "A"]),
        json!(["A", "A*", " B "]),
    );
    named["legacy"] = json!({"value":1});
    put(
        &app.store,
        "profiles",
        &json!([
            named,
            profile("p2", "Mixed", json!([" A ", " B ", "A**"]), json!(["B"]))
        ]),
    );
    put(
        &app.store,
        "aliases",
        &json!([{"personId":1,"zoomName":"Nickname"}]),
    );
    migrate_groups(&app.store).unwrap();
    let api = api(&app);
    let initial = docs(&app.store);
    let expected = revisions(&app.store);
    assert_eq!(
        call_json(
            &api,
            "POST",
            DELETE,
            json!({"code":" A ","expectedRevisions":expected})
        )
        .await,
        (
            StatusCode::CONFLICT,
            json!({"error":"would_widen_profile","profiles":["p"]})
        )
    );
    assert_eq!(
        call_json(
            &api,
            "POST",
            RENAME,
            json!({"from":"A","to":"b","expectedRevisions":expected})
        )
        .await,
        (StatusCode::CONFLICT, json!({"error":"code_conflict"}))
    );
    for (from, to, expected_status) in [
        ("a", "Other", StatusCode::NOT_FOUND),
        ("A", "Bad*", StatusCode::BAD_REQUEST),
    ] {
        assert_eq!(
            call_json(
                &api,
                "POST",
                RENAME,
                json!({"from":from,"to":to,"expectedRevisions":expected})
            )
            .await
            .0,
            expected_status
        );
    }
    assert_eq!(
        call_json(
            &api,
            "POST",
            DELETE,
            json!({"code":"missing","expectedRevisions":expected})
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(docs(&app.store), initial);

    assert_eq!(
        call_json(
            &api,
            "POST",
            RENAME,
            json!({"from":" A ","to":" a ","name":" Name ","expectedRevisions":expected})
        )
        .await,
        (
            StatusCode::OK,
            json!({"revisions":{"groups":2,"roster":2,"profiles":2}})
        )
    );
    let current = record_config(&app.store, true).unwrap();
    assert_eq!(current["roster"][0]["group"], "a");
    assert_eq!(current["roster"][0]["legacy"], true);
    assert_eq!(current["aliases"][0]["zoomName"], "Nickname");
    assert_eq!(
        current["profiles"][0]["includedSubgroups"],
        json!(["a", "a"])
    );
    assert_eq!(
        current["profiles"][0]["groupSortOrder"],
        json!(["a", "A*", " B "])
    );
    assert_eq!(current["profiles"][0]["legacy"], json!({"value":1}));
    assert_eq!(
        current["profiles"][1]["includedSubgroups"],
        json!(["a", " B ", "A**"])
    );
    let renamed = docs(&app.store);
    assert_eq!(renamed[0].1[0], json!({"code":"a","name":"Name"}));
    assert_eq!(
        call_json(
            &api,
            "POST",
            DELETE,
            json!({"code":"B","expectedRevisions":expected})
        )
        .await,
        (
            StatusCode::CONFLICT,
            json!({"error":"stale_revision","key":"groups","revision":2})
        )
    );
    assert_eq!(docs(&app.store), renamed);
    assert_eq!(
        call_json(
            &api,
            "POST",
            DELETE,
            json!({"code":"B","expectedRevisions":revisions(&app.store)})
        )
        .await
        .0,
        StatusCode::OK
    );
    let current = record_config(&app.store, false).unwrap();
    assert_eq!(current["roster"][1]["group"], "");
    assert_eq!(current["profiles"][0]["groupSortOrder"], json!(["a", "A*"]));
    assert_eq!(
        current["profiles"][1]["includedSubgroups"],
        json!(["a", "A**"])
    );
    assert_eq!(current["profiles"][1]["groupSortOrder"], json!([]));
}

#[tokio::test]
async fn past_native_records_rederive_group_codes_and_imported_rows_keep_their_codes() {
    let (mut app, _) = deletion_test_app("rg-records");
    app.provider = Arc::new(crate::record::EngineRecordProvider);
    put(
        &app.store,
        "roster",
        &json!([{"personId":1,"canonicalName":"Person","group":"Before"}]),
    );
    put(
        &app.store,
        "profiles",
        &json!([profile("p", "All", json!([]), json!(["Before"]))]),
    );
    migrate_groups(&app.store).unwrap();
    app.store
        .upsert_meeting(
            &json!({"instanceId":"native","startedAt":1000}),
            Some((2000, "ended".into())),
            1,
        )
        .unwrap();
    app.store
        .put_state(
            "native",
            0,
            &json!({"mode":"roster","selectedProfileId":"p"}),
            1,
        )
        .unwrap()
        .unwrap();
    app.store
        .upsert_meeting(
            &json!({"instanceId":"imported","startedAt":1000,"source":"imported",
        "importedRecord":{"rows":[{"personId":1,"group":"Before"}]}}),
            Some((2000, "ended".into())),
            1,
        )
        .unwrap();
    let api = config_routes()
        .route("/api/meetings/:id/record", axum::routing::get(api_record))
        .route(
            "/api/meetings/:id/export",
            axum::routing::get(api_record_export),
        )
        .with_state(app.clone());
    let (status, native) = call_json(&api, "GET", "/api/meetings/native/record", Value::Null).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(native["rows"][0]["group"], "Before");
    assert_eq!(call_json(&api, "POST", RENAME, json!({"from":"Before","to":"After","name":"Friendly label","expectedRevisions":revisions(&app.store)})).await.0, StatusCode::OK);
    let (_, native) = call_json(&api, "GET", "/api/meetings/native/record", Value::Null).await;
    assert_eq!(native["rows"][0]["group"], "After");
    let (_, imported) = call_json(&api, "GET", "/api/meetings/imported/record", Value::Null).await;
    assert_eq!(imported["rows"][0]["group"], "Before");
    let req = Request::builder()
        .uri("/api/meetings/native/export?kind=summary&language=en")
        .body(Body::empty())
        .unwrap();
    let response = api.clone().oneshot(req).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let csv = std::str::from_utf8(&bytes).unwrap();
    assert!(csv.lines().next().unwrap().contains(",group,role,"));
    assert!(csv.lines().nth(1).unwrap().contains(",After,"));
    assert!(!csv.contains("Friendly label"));
    assert_eq!(
        call_json(
            &api,
            "POST",
            DELETE,
            json!({"code":"After","expectedRevisions":revisions(&app.store)})
        )
        .await
        .0,
        StatusCode::OK
    );
    let (_, native) = call_json(&api, "GET", "/api/meetings/native/record", Value::Null).await;
    assert!(matches!(
        native["rows"][0]["group"].as_str(),
        Some("" | "__UNGROUPED__")
    ));
    let (_, imported) = call_json(&api, "GET", "/api/meetings/imported/record", Value::Null).await;
    assert_eq!(imported["rows"][0]["group"], "Before");
}

#[tokio::test]
async fn normal_roster_and_profile_saves_derive_groups_and_preserve_existing_tokens() {
    let (app, _) = deletion_test_app("rg-config-saves");
    put(
        &app.store,
        "roster",
        &json!([{"personId":1,"canonicalName":"First","group":"旧，组"}]),
    );
    put(
        &app.store,
        "profiles",
        &json!([
            profile("default-all", "All participants", json!([]), json!([])),
            profile("p", "Profile", json!([" A\n* ", "旧，组"]), json!([]))
        ]),
    );
    migrate_groups(&app.store).unwrap();
    let api = api(&app);
    let roster_uri = "/api/config/roster";
    let profiles_uri = "/api/config/profiles";
    let roster = json!([
        {"personId":1,"canonicalName":"First","group":"旧，组"},
        {"personId":2,"canonicalName":"Second","group":" A "},
        {"personId":3,"canonicalName":"Third","group":" __UNGROUPED__ "}
    ]);
    let (status, saved) = call_json(
        &api,
        "PUT",
        roster_uri,
        json!({"revision":1,"value":roster}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(saved["value"][1]["group"], "A");
    assert_eq!(saved["value"][2]["group"], "");
    assert_eq!(
        docs(&app.store)[0].1,
        json!([{"code":"旧，组","name":""},{"code":"A","name":""}])
    );

    let previous = docs(&app.store);
    for code in ["a", "bad，new", "未分组"] {
        let mut invalid = roster.clone();
        invalid[1]["group"] = json!(code);
        let (status, err) = call_json(
            &api,
            "PUT",
            roster_uri,
            json!({"revision":2,"value":invalid}),
        )
        .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(err["error"], "validation_error");
        assert_eq!(docs(&app.store), previous);
    }

    let mut profiles = previous[2].1.clone();
    profiles[1]["groupSortOrder"] = json!([" Exact?[]{} ", "Team?[]{}**"]);
    let (status, saved) = call_json(
        &api,
        "PUT",
        profiles_uri,
        json!({"revision":1,"value":profiles}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        saved["value"][1]["includedSubgroups"],
        json!([" A\n* ", "旧，组"])
    );
    assert_eq!(
        saved["value"][1]["groupSortOrder"],
        json!(["Exact?[]{}", "Team?[]{}**"])
    );
    let patterns = vec!["Team?[]{}**".into()];
    assert!(attend_engine::profile_includes_group(
        &patterns,
        "Team?[]{} suffix"
    ));
    assert!(!attend_engine::profile_includes_group(
        &patterns,
        "TeamX suffix"
    ));
    assert_eq!(docs(&app.store)[0].1[2]["code"], "Exact?[]{}");
    let previous = docs(&app.store);
    for pattern in ["bad;exact", "Team*,split", "__UNGROUPED__"] {
        profiles[1]["groupSortOrder"] = json!([pattern]);
        assert_eq!(
            call_json(
                &api,
                "PUT",
                profiles_uri,
                json!({"revision":2,"value":profiles})
            )
            .await
            .0,
            StatusCode::UNPROCESSABLE_ENTITY
        );
        assert_eq!(docs(&app.store), previous);
    }
}

#[tokio::test]
async fn profile_import_preview_and_commit_validate_and_ensure_exact_patterns() {
    let (app, _) = deletion_test_app("rg-profile-import");
    put(
        &app.store,
        "profiles",
        &json!([profile(
            "default-all",
            "All participants",
            json!([]),
            json!([])
        )]),
    );
    let api = api(&app);
    let mut incoming =
        json!({"profiles":[profile("new", "Imported", json!(["New", "x**"]), json!(["Order"]))]});
    let before = docs(&app.store);
    let (status, plan) = call_json(
        &api,
        "POST",
        "/api/profiles/import/preview",
        incoming.clone(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(docs(&app.store), before);
    assert_eq!(
        call_json(&api, "POST", "/api/profiles/import/commit", plan.clone())
            .await
            .0,
        StatusCode::OK
    );
    assert_eq!(
        docs(&app.store)[0].1,
        json!([{"code":"New","name":""},{"code":"Order","name":""}])
    );
    assert_eq!(
        call_json(&api, "POST", "/api/profiles/import/commit", plan)
            .await
            .0,
        StatusCode::CONFLICT
    );
    incoming["profiles"][0]["includedSubgroups"] = json!(["No,split"]);
    assert_eq!(
        call_json(&api, "POST", "/api/profiles/import/preview", incoming)
            .await
            .0,
        StatusCode::UNPROCESSABLE_ENTITY
    );
}

#[tokio::test]
async fn group_csv_matches_exact_then_unique_and_recomputes_from_original_bytes() {
    let (app, _) = deletion_test_app("rg-csv");
    put(
        &app.store,
        "groups",
        &json!([
            {"code":"Team","name":"Upper"},{"code":"team","name":"Lower"},
            {"code":"Only","name":"Kept"},{"code":"旧，组","name":"Legacy"}
        ]),
    );
    let api = api(&app);
    let csv = "分组代码,分组名称,删除\nTeam,\"中文，带\"\"引号\"\"\"\nteam,lower renamed\nTEAM,ambiguous\nONLY,,否\nOnly,repeat\n\"旧，组\",legacy renamed\nNew,name,unknown\nAdd,\"Commas, remain\"\nADD,repeat\n";
    let before = docs(&app.store);
    let (status, plan) = call_json(
        &api,
        "POST",
        CSV_PREVIEW,
        json!({"csvBytes":csv.as_bytes()}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(plan["expectedRevisions"], revisions(&app.store));
    assert_eq!(
        plan["changes"][0],
        json!({"row":2,"action":"Update","code":"Team",
        "before":{"code":"Team","name":"Upper"},"after":{"code":"Team","name":"中文，带\"引号\""},"notes":""})
    );
    let changes = plan["changes"].as_array().unwrap();
    let actions: Vec<_> = changes
        .iter()
        .map(|change| change["action"].as_str().unwrap())
        .collect();
    assert_eq!(
        actions,
        ["Update", "Update", "Reject", "Update", "Reject", "Update", "Reject", "Add", "Reject"]
    );
    assert!(plan["changes"][2]["notes"]
        .as_str()
        .unwrap()
        .contains("ambiguous"));
    assert!(plan["changes"][4]["notes"]
        .as_str()
        .unwrap()
        .contains("more than once"));
    assert_eq!(plan["value"][2]["name"], "Kept");
    assert_eq!(
        plan["value"][3],
        json!({"code":"旧，组","name":"legacy renamed"})
    );
    assert_eq!(plan["value"][4]["name"], "Commas, remain");
    assert_eq!(docs(&app.store), before);

    let commit = json!({"csv":csv,"expectedRevisions":plan["expectedRevisions"],"value":[{"code":"Forged","name":""}]});
    put(&app.store, "roster", &json!([]));
    assert_eq!(
        call_json(&api, "POST", CSV_COMMIT, commit.clone()).await,
        (
            StatusCode::CONFLICT,
            json!({"error":"stale_revision","key":"roster","revision":1})
        )
    );
    put(&app.store, "profiles", &json!([]));
    let mut commit = commit;
    commit["expectedRevisions"]["roster"] = json!(1);
    assert_eq!(
        call_json(&api, "POST", CSV_COMMIT, commit.clone()).await,
        (
            StatusCode::CONFLICT,
            json!({"error":"stale_revision","key":"profiles","revision":1})
        )
    );
    assert_eq!(docs(&app.store)[0], before[0]);
    commit["expectedRevisions"] = revisions(&app.store);
    assert_eq!(
        call_json(&api, "POST", CSV_COMMIT, commit).await,
        (
            StatusCode::OK,
            json!({"revisions":{"groups":2,"roster":2,"profiles":2}})
        )
    );
    assert_eq!(docs(&app.store)[0].1, plan["value"]);

    for csv in [
        "code,name\nA,\"unclosed",
        "code，name\nA，B",
        "name\nA",
        "code\nA",
    ] {
        assert_eq!(
            call_json(&api, "POST", CSV_PREVIEW, json!({"csv":csv}))
                .await
                .0,
            StatusCode::BAD_REQUEST
        );
    }
    assert_eq!(
        call_json(&api, "POST", CSV_PREVIEW, json!({"csvBytes":[300]}))
            .await
            .0,
        StatusCode::BAD_REQUEST
    );
    put(&app.store, "settings", &json!({"exportLanguage":"zh-CN"}));
    for (url, header) in [
        ("/api/config/groups/export", "分组代码,分组名称"),
        ("/api/config/groups/export?language=en", "code,name"),
    ] {
        let res = api
            .clone()
            .oneshot(Request::builder().uri(url).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        assert_eq!(res.headers()["content-type"], "text/csv; charset=utf-8");
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        let text = std::str::from_utf8(&bytes).unwrap();
        assert!(text.starts_with(&format!("\u{feff}{header}\r\n")));
        assert!(text.contains("Team,\"中文，带\"\"引号\"\"\"\r\n"));
    }
}

#[tokio::test]
async fn group_csv_rejects_the_row_that_would_empty_profile_scope() {
    let (app, _) = deletion_test_app("rg-csv-delete");
    put(
        &app.store,
        "roster",
        &json!([
            {"personId":1,"canonicalName":"First","group":" A "},
            {"personId":2,"canonicalName":"Second","group":"A","active":false},
            {"personId":3,"canonicalName":"Third","group":"a","active":false}
        ]),
    );
    put(
        &app.store,
        "profiles",
        &json!([
            profile(
                "p",
                "Only two",
                json!([" A ", "B"]),
                json!(["A", "A**", "B*"])
            ),
            profile(
                "wild",
                "Wildcard",
                json!([" A** ", "a*", " A** "]),
                json!(["*"])
            ),
            profile("lower", "Lowercase", json!(["a"]), json!(["a"])),
            profile("sort", "Sort only", json!([]), json!([" A "])),
        ]),
    );
    migrate_groups(&app.store).unwrap();
    let api = api(&app);
    let csv = "code,name,delete\nA,,yes\nB,,true\nA,,1";
    let (status, plan) = call_json(&api, "POST", CSV_PREVIEW, json!({"csv":csv})).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(plan["changes"][0]["action"], "Delete");
    assert!(plan["changes"][0]["after"].is_null());
    assert_eq!(
        plan["changes"][0]["impact"],
        json!({"total":2,"inactive":1,"affected":[
            {"id":"p","name":"Only two","scope":true,"sort":true,"losses":[
                {"field":"groupSortOrder","token":"A**"}
            ]},
            {"id":"wild","name":"Wildcard","scope":false,"sort":false,"losses":[
                {"field":"includedSubgroups","token":" A** "},
                {"field":"groupSortOrder","token":"*"}
            ]},
            {"id":"sort","name":"Sort only","scope":false,"sort":true,"losses":[]}
        ]})
    );
    assert_eq!(plan["changes"][1]["action"], "Reject");
    assert!(plan["changes"][1]["notes"]
        .as_str()
        .unwrap()
        .contains("Only two"));
    assert_eq!(plan["changes"][2]["action"], "Reject");
    assert!(plan["changes"][1].get("impact").is_none());
    assert!(plan["changes"][2].get("impact").is_none());
    assert_eq!(docs(&app.store)[1].1[0]["group"], " A ");
    assert_eq!(
        call_json(
            &api,
            "POST",
            CSV_COMMIT,
            json!({"csv":csv,"expectedRevisions":plan["expectedRevisions"]})
        )
        .await
        .0,
        StatusCode::OK
    );
    let saved = docs(&app.store);
    assert_eq!(
        saved[0].1,
        json!([{"code":"a","name":""},{"code":"B","name":""}])
    );
    assert_eq!(saved[1].1[0]["group"], "");
    assert_eq!(saved[1].1[1]["group"], "");
    assert_eq!(saved[1].1[2]["group"], "a");
    assert_eq!(saved[2].1[0]["includedSubgroups"], json!(["B"]));
    assert_eq!(saved[2].1[0]["groupSortOrder"], json!(["A**", "B*"]));
    assert_eq!(
        call_json(
            &api,
            "POST",
            CSV_COMMIT,
            json!({"csv":"code,name,delete\nB,,yes","expectedRevisions":revisions(&app.store)})
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(docs(&app.store), saved);
}

#[tokio::test]
async fn bridge_subscribers_receive_one_event_per_committed_group_cascade() {
    let (app, _) = deletion_test_app("rg-bridge");
    put(
        &app.store,
        "groups",
        &json!([{"code":"A","name":""},{"code":"B","name":""},{"code":"Lock","name":""}]),
    );
    put(
        &app.store,
        "profiles",
        &json!([profile("p", "Locked scope", json!(["Lock"]), json!([]))]),
    );
    let api = api(&app);
    let mut subscriber = app.tx.subscribe();
    let initial = revisions(&app.store);
    let csv = "code,name,delete\nB,,yes";
    for (uri, body, expected) in [
        (
            RENAME,
            json!({"from":"A","to":"Renamed","expectedRevisions":{"groups":0,"roster":0,"profiles":0}}),
            StatusCode::CONFLICT,
        ),
        (
            DELETE,
            json!({"code":"Lock","expectedRevisions":initial}),
            StatusCode::CONFLICT,
        ),
        (
            CSV_COMMIT,
            json!({"csv":"code,name,delete\nLock,,yes","expectedRevisions":initial}),
            StatusCode::BAD_REQUEST,
        ),
        (CSV_PREVIEW, json!({"csv":csv}), StatusCode::OK),
    ] {
        assert_eq!(call_json(&api, "POST", uri, body).await.0, expected);
        assert_eq!(subscriber.try_recv(), Err(TryRecvError::Empty));
        assert_eq!(revisions(&app.store), initial);
    }
    for (uri, mut body) in [
        (RENAME, json!({"from":"A","to":"Renamed"})),
        (DELETE, json!({"code":"Renamed"})),
        (CSV_COMMIT, json!({"csv":csv})),
    ] {
        body["expectedRevisions"] = revisions(&app.store);
        let (status, response) = call_json(&api, "POST", uri, body).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(
            subscriber.try_recv().unwrap(),
            json!({"type":"config_changed"})
        );
        assert_eq!(subscriber.try_recv(), Err(TryRecvError::Empty));
        assert_eq!(revisions(&app.store), response["revisions"]);
    }
    assert_eq!(docs(&app.store)[0].1, json!([{"code":"Lock","name":""}]));
}

#[tokio::test]
async fn roster_csv_blank_preserves_groups_and_explicit_tokens_clear_them() {
    let (app, _) = deletion_test_app("rg-roster-csv");
    put(
        &app.store,
        "roster",
        &json!([
            {"personId":1,"canonicalName":"One","group":" Keep ","unknown":"metadata"},
            {"personId":2,"canonicalName":"Two","group":"A"},
            {"personId":3,"canonicalName":"Three","group":"A"},
            {"personId":4,"canonicalName":"Four","group":"A"},
            {"personId":5,"canonicalName":"Five","group":"旧，组"},
            {"personId":8,"canonicalName":"Eight","group":" Ungrouped "}
        ]),
    );
    migrate_groups(&app.store).unwrap();
    let api = api(&app);
    let csv = "id，姓名，分组\n1，，\n2，，__UNGROUPED__\n3，，未分组\n4，，uNgRoUpEd\n5，，\"旧，组\"\n6，Six，New\n7，Seven，invalid;code\n8，，  Ungrouped  ";
    let (status, preview) = call_json(
        &api,
        "POST",
        "/api/config/roster/import/preview",
        json!({"csv":csv}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(preview["changes"][6]["action"], "Reject");
    assert_eq!(preview["value"][0]["group"], " Keep ");
    assert_eq!(preview["value"][0]["unknown"], "metadata");
    for n in 1..4 {
        assert_eq!(preview["value"][n]["group"], "");
    }
    assert_eq!(preview["value"][4]["group"], "旧，组");
    assert_eq!(preview["value"][5]["group"], "Ungrouped");
    assert_eq!(
        call_json(&api, "POST", "/api/config/roster/import/commit", preview)
            .await
            .0,
        StatusCode::OK
    );
    assert_eq!(docs(&app.store)[0].1[4]["code"], "New");
}

#[tokio::test]
async fn rg1c_roster_csv_keeps_fullwidth_comma_in_an_ascii_delimited_cell() {
    let (app, _) = deletion_test_app("rg-roster-ascii");
    let api = api(&app);
    for legacy in [false, true] {
        let groups = if legacy {
            json!([{"code":"A","name":""},{"code":"A，B","name":""}])
        } else {
            json!([{"code":"A","name":""}])
        };
        put(&app.store, "groups", &groups);
        put(
            &app.store,
            "roster",
            &json!([{"personId":1,"canonicalName":"One","group":""}]),
        );
        let (status, plan) = call_json(
            &api,
            "POST",
            ROSTER_CSV_PREVIEW,
            json!({"csv":"id,group\n1,A，B"}),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let expected = if legacy { "A，B" } else { "" };
        assert_eq!(
            plan["changes"][0]["action"],
            if legacy { "Update" } else { "Reject" }
        );
        assert_eq!(plan["value"][0]["group"], expected);
        assert_eq!(
            call_json(&api, "POST", ROSTER_CSV_COMMIT, plan).await.0,
            StatusCode::OK
        );
        assert_eq!(docs(&app.store)[0].1, groups);
        assert_eq!(docs(&app.store)[1].1[0]["group"], expected);
    }
}

#[tokio::test]
async fn rg1c_roster_csv_rejects_extra_cells_and_keeps_short_rows() {
    let (app, _) = deletion_test_app("rg-roster-overflow");
    let api = api(&app);
    let roster = json!([
        {"personId":1,"canonicalName":"One","group":"Keep"},
        {"personId":2,"canonicalName":"Two","group":"Keep"},
        {"personId":3,"canonicalName":"Three","group":"Keep"}
    ]);
    put(&app.store, "roster", &roster);
    migrate_groups(&app.store).unwrap();
    // The header contains both commas. ASCII wins, and the optional final
    // column can be omitted. A trailing empty cell still counts as extra.
    let csv =
        "id,group,delete,ignored，header\r\n1,New,,ignored,extra\r\n2,,yes,ignored,\r\n3,Changed";
    let (status, plan) = call_json(&api, "POST", ROSTER_CSV_PREVIEW, json!({"csv":csv})).await;
    assert_eq!(status, StatusCode::OK);
    for (index, row) in [2, 3].into_iter().enumerate() {
        let change = &plan["changes"][index];
        assert_eq!(change["row"], row);
        assert_eq!(change["action"], "Reject");
        assert!(change["notes"].as_str().unwrap().contains("extra"));
        assert_eq!(plan["value"][index], roster[index]);
    }
    assert_eq!(plan["changes"][2]["action"], "Update");
    assert_eq!(plan["value"][2]["group"], "Changed");
    let expected = plan["value"].clone();
    assert_eq!(
        call_json(&api, "POST", ROSTER_CSV_COMMIT, plan).await.0,
        StatusCode::OK
    );
    let [(_, groups), (_, saved), _] = docs(&app.store);
    assert_eq!(saved, expected);
    assert_eq!(
        groups,
        json!([{"code":"Keep","name":""},{"code":"Changed","name":""}])
    );
}

#[tokio::test]
async fn rg1c_roster_csv_uses_the_unquoted_fullwidth_header_delimiter() {
    let (app, _) = deletion_test_app("rg-roster-fullwidth");
    let api = api(&app);
    let csv = "\u{feff}id，\"ignored,\"\"header\"\"\nline\"，姓名，分组\r\n1，，\"Name， with, comma\"\"s\"\"\nline\"，New\r\n2，，Last, First，New";
    let (status, plan) = call_json(
        &api,
        "POST",
        ROSTER_CSV_PREVIEW,
        json!({"csvBytes":csv.as_bytes()}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(plan["changes"][0]["action"], "Add");
    assert_eq!(
        plan["value"][0]["canonicalName"],
        "Name， with, comma\"s\"\nline"
    );
    assert_eq!(plan["value"][0]["group"], "New");
    assert_eq!(plan["value"][1]["canonicalName"], "Last, First");
    assert_eq!(
        call_json(&api, "POST", ROSTER_CSV_COMMIT, plan).await.0,
        StatusCode::OK
    );
    assert_eq!(docs(&app.store)[1].1[0]["group"], "New");
}

#[tokio::test]
async fn roster_csv_export_round_trips_ungrouped_and_legacy_assignments() {
    for (language, localized, header) in [
        (
            "en",
            "Ungrouped",
            "id,canonicalName,pinyin,group,active,delete",
        ),
        ("zh-TW", "未分组", "id,姓名,拼音,分组,启用,删除"),
    ] {
        for collision in [false, true] {
            let (app, _) = deletion_test_app(&format!("rg-roster-export-{language}-{collision}"));
            let mut roster = json!([
                {"personId":1,"canonicalName":"Missing"},
                {"personId":2,"canonicalName":"Empty","group":""},
                {"personId":3,"canonicalName":"Whitespace","group":"  "},
                {"personId":4,"canonicalName":"Sentinel","group":" __UNGROUPED__ "},
                {"personId":5,"canonicalName":"旧，名","pinyin":"quoted\"\nASCII,","group":"旧，组","active":false},
                {"personId":6,"canonicalName":"Legacy case","group":"UNGROUPED"}
            ]);
            if collision {
                roster.as_array_mut().unwrap().extend([
                    json!({"personId":7,"canonicalName":"Legacy EN","group":" Ungrouped "}),
                    json!({"personId":8,"canonicalName":"Legacy ZH","group":" 未分组 "}),
                ]);
            }
            put(&app.store, "roster", &roster);
            migrate_groups(&app.store).unwrap();
            let api = api(&app);
            let uri = format!("/api/config/roster/export?language={language}");
            let response = api
                .clone()
                .oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap())
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::OK);
            let bytes = response.into_body().collect().await.unwrap().to_bytes();
            let csv = std::str::from_utf8(&bytes).unwrap();
            assert!(csv.starts_with(&format!("\u{feff}{header}\r\n")));
            let clear = if collision {
                "__UNGROUPED__"
            } else {
                localized
            };
            for (id, name) in ["Missing", "Empty", "Whitespace", "Sentinel"]
                .iter()
                .enumerate()
            {
                assert!(csv.contains(&format!("{},{name},,{clear},true,\r\n", id + 1)));
            }
            assert!(csv.contains("5,\"旧，名\",\"quoted\"\"\nASCII,\",\"旧，组\",false,\r\n"));

            let mut changed = roster.clone();
            for person in changed.as_array_mut().unwrap() {
                person["group"] = json!("Before");
                person["canonicalName"] = json!(format!("Changed {}", person["personId"]));
                person["pinyin"] = json!("changed");
                person["active"] = json!(true);
            }
            put(&app.store, "roster", &changed);
            migrate_groups(&app.store).unwrap();
            let (status, plan) = call_json(
                &api,
                "POST",
                "/api/config/roster/import/preview",
                json!({"csvBytes":bytes.as_ref()}),
            )
            .await;
            assert_eq!(status, StatusCode::OK);
            let mut expected = vec!["", "", "", "", "旧，组", "UNGROUPED"];
            if collision {
                expected.extend(["Ungrouped", "未分组"]);
            }
            let changes = plan["changes"].as_array().unwrap();
            assert_eq!(changes.len(), expected.len());
            for (change, group) in changes.iter().zip(&expected) {
                assert_eq!(change["action"], "Update");
                assert_eq!(change["after"]["group"], *group);
            }
            assert_eq!(
                call_json(&api, "POST", "/api/config/roster/import/commit", plan)
                    .await
                    .0,
                StatusCode::OK
            );
            let saved = docs(&app.store);
            let saved = saved[1].1.as_array().unwrap();
            for (person, group) in saved.iter().zip(expected) {
                assert_eq!(person["group"], group);
            }
            assert_eq!(saved[4], roster[4]);
        }
    }
}

#[tokio::test]
async fn backups_replace_groups_and_keep_old_cascade_revisions_stale_across_restore_and_reset() {
    let (app, _) = deletion_test_app("rg-backup");
    let api = api(&app);
    let mut subscriber = app.tx.subscribe();
    let attendflow = json!({"schemaVersion":3,"sessions":[],
        "rosterPeople":[{"personId":1,"canonicalName":"Person","group":"Used"}],
        "attendanceProfiles":[{"id":"p","groupSortOrder":["Sort"]}],
        "rosterGroups":[{"code":" case ","name":"Lower"},{"code":"Case","name":"Upper"},
            {"code":"旧，组","name":"Legacy"}]
    });
    let (status, plan) = call_json(&api, "POST", "/api/backup/preview", attendflow.clone()).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(plan["backup"]["groups"], 5);
    assert_eq!(subscriber.try_recv(), Err(TryRecvError::Empty));
    assert_eq!(
        call_json(&api, "POST", "/api/backup", attendflow).await.0,
        StatusCode::OK
    );
    assert_eq!(
        subscriber.try_recv().unwrap(),
        json!({"type":"config_changed"})
    );
    assert_eq!(
        subscriber.try_recv().unwrap(),
        json!({"type":"state_updated"})
    );
    let expected_before_restore = revisions(&app.store);
    let (_, exported) = call_json(&api, "GET", "/api/backup", Value::Null).await;
    assert_eq!(exported["version"], 3);
    assert_eq!(
        exported["rosterGroups"],
        json!([
            {"code":" case ","name":"Lower"},{"code":"Case","name":"Upper"},{"code":"旧，组","name":"Legacy"},
            {"code":"Used","name":""},{"code":"Sort","name":""}
        ])
    );
    let before = docs(&app.store);
    for malformed in [
        Value::Null,
        json!({"code":"Used"}),
        json!([{"code":"Used"}]),
        json!([{"code":"Used","name":"Bad\nname"}]),
        json!([{"code":"Used","name":""},{"code":" Used ","name":""}]),
    ] {
        let mut bad = exported.clone();
        bad["rosterGroups"] = malformed;
        assert_eq!(
            call_json(&api, "POST", "/api/backup", bad).await.0,
            StatusCode::UNPROCESSABLE_ENTITY
        );
        assert_eq!(docs(&app.store), before);
    }
    assert_eq!(subscriber.try_recv(), Err(TryRecvError::Empty));

    let mut old = exported;
    old.as_object_mut().unwrap().remove("rosterGroups");
    old["rosterPeople"][0]["canonicalName"] = json!("Restored");
    assert_eq!(
        call_json(&api, "POST", "/api/backup", old).await.0,
        StatusCode::OK
    );
    assert_eq!(
        docs(&app.store)[0].1,
        json!([{"code":"Used","name":""},{"code":"Sort","name":""}])
    );
    assert_eq!(
        call_json(
            &api,
            "POST",
            RENAME,
            json!({"from":"Used","to":"Renamed","expectedRevisions":expected_before_restore})
        )
        .await,
        (
            StatusCode::CONFLICT,
            json!({"error":"stale_revision","key":"groups","revision":2})
        )
    );
    let expected_before_reset = revisions(&app.store);
    let (status, reset) = call_json(&api, "DELETE", "/api/local-data", Value::Null).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(reset["groups"], 2);
    assert_eq!(docs(&app.store)[0], (3, json!([])));
    for expected in [
        "config_changed",
        "state_updated",
        "config_changed",
        "state_updated",
    ] {
        assert_eq!(subscriber.try_recv().unwrap(), json!({"type":expected}));
    }
    assert_eq!(
        call_json(
            &api,
            "POST",
            DELETE,
            json!({"code":"Used","expectedRevisions":expected_before_reset})
        )
        .await,
        (
            StatusCode::CONFLICT,
            json!({"error":"stale_revision","key":"groups","revision":3})
        )
    );
    assert_eq!(subscriber.try_recv(), Err(TryRecvError::Empty));
}

#[tokio::test]
async fn presets_check_group_revisions_and_replace_or_derive_the_group_list() {
    let (app, _) = deletion_test_app("rg-preset");
    let api = api(&app);
    put(
        &app.store,
        "groups",
        &json!([{"code":"Old","name":"Old name"}]),
    );
    let mut preset = json!({"version":3,
        "rosterPeople":[{"personId":7,"canonicalName":"Person","group":"New"}],
        "aliasMappings":[],"attendanceProfiles":[{"id":"p","includedSubgroups":["Exact","x*"]}],
        "rosterGroups":[{"code":"New","name":"New name"},{"code":"legacy，code","name":"Legacy"}]
    });
    let (status, plan) = call_json(&api, "POST", PRESET_PREVIEW, preset.clone()).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(plan["current"]["groups"], 1);
    assert_eq!(plan["incoming"]["groups"], 3);
    assert_eq!(plan["revisions"]["groups"], 1);
    preset["expectedRevisions"] = plan["revisions"].clone();
    let mut missing = preset.clone();
    missing["expectedRevisions"]
        .as_object_mut()
        .unwrap()
        .remove("groups");
    assert_eq!(
        call_json(&api, "POST", PRESET, missing).await.0,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    put(
        &app.store,
        "groups",
        &json!([{"code":"Different","name":""}]),
    );
    let before = docs(&app.store);
    assert_eq!(
        call_json(&api, "POST", PRESET, preset.clone()).await,
        (
            StatusCode::CONFLICT,
            json!({"error":"stale_revision","key":"groups","revision":2})
        )
    );
    assert_eq!(docs(&app.store), before);
    preset["expectedRevisions"]["groups"] = json!(2);
    let mut invalid = preset.clone();
    invalid["rosterGroups"] = json!([{"code":"New","name":""},{"code":" New ","name":""}]);
    assert_eq!(
        call_json(&api, "POST", PRESET_PREVIEW, invalid.clone())
            .await
            .0,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    assert_eq!(
        call_json(&api, "POST", PRESET, invalid).await.0,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    assert_eq!(docs(&app.store), before);
    let (status, imported) = call_json(&api, "POST", PRESET, preset.clone()).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(imported["imported"]["rosterGroups"], 3);
    assert_eq!(
        docs(&app.store)[0].1,
        json!([
            {"code":"New","name":"New name"},{"code":"legacy，code","name":"Legacy"},{"code":"Exact","name":""}
        ])
    );
    preset.as_object_mut().unwrap().remove("rosterGroups");
    let (status, refreshed) = call_json(&api, "POST", PRESET_PREVIEW, preset.clone()).await;
    assert_eq!(status, StatusCode::OK);
    preset["expectedRevisions"] = refreshed["revisions"].clone();
    assert_eq!(
        call_json(&api, "POST", PRESET, preset).await.0,
        StatusCode::OK
    );
    assert_eq!(
        docs(&app.store)[0].1,
        json!([{"code":"New","name":""},{"code":"Exact","name":""}])
    );
}

#[tokio::test]
async fn seed_updates_an_exact_group_name_and_rejects_case_only_collisions_atomically() {
    let (app, _) = deletion_test_app("rg-seed");
    let api = api(&app);
    put(
        &app.store,
        "groups",
        &json!([{"code":"STAFF-ADM","name":"Old"},{"code":"stu-hs","name":"Old"}]),
    );
    let example_uri = "/api/config/example-data";
    let mut seed = json!({"roster":[{"personId":1,"canonicalName":"Person","group":"STAFF-ADM"}],
        "aliases":[{"personId":1,"zoomName":"Nickname"}],
        "profiles":[{"id":"demo","includedSubgroups":["STAFF-*","学生-高中"],"groupSortOrder":["STU-MS"]}],
        "rosterGroups":[{"code":"STAFF-ADM","name":"Administrative staff"},{"code":"STU-HS","name":"High school students"}]
    });
    let snapshot = app
        .store
        .get_docs(["groups", "roster", "profiles", "aliases"])
        .unwrap();
    let (status, reason) = call_json(&api, "POST", example_uri, seed.clone()).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(reason["message"].as_str().unwrap().contains("STU-HS"));
    assert_eq!(
        app.store
            .get_docs(["groups", "roster", "profiles", "aliases"])
            .unwrap(),
        snapshot
    );
    seed["rosterGroups"][1] = json!({"code":"学生-高中","name":"高中部学生"});
    assert_eq!(
        call_json(&api, "POST", example_uri, seed).await.0,
        StatusCode::OK
    );
    assert_eq!(
        docs(&app.store)[0].1,
        json!([
            {"code":"STAFF-ADM","name":"Administrative staff"},{"code":"stu-hs","name":"Old"},
            {"code":"学生-高中","name":"高中部学生"},{"code":"STU-MS","name":""}
        ])
    );
    assert_eq!(
        app.store.get_doc("aliases").unwrap().1[0]["zoomName"],
        "Nickname"
    );
}

#[tokio::test]
async fn group_and_backup_routes_reject_foreign_origins_before_handling_requests() {
    let (app, _) = deletion_test_app("rg-origins");
    let api = api(&app);
    let before = docs(&app.store);
    let mut subscriber = app.tx.subscribe();
    for (method, uri) in [
        ("GET", GROUPS),
        ("PUT", GROUPS),
        ("POST", RENAME),
        ("POST", DELETE),
        ("GET", "/api/config/groups/export"),
        ("POST", CSV_PREVIEW),
        ("POST", CSV_COMMIT),
        ("POST", "/api/config/example-data"),
        ("GET", "/api/backup"),
        ("POST", "/api/backup"),
        ("POST", "/api/backup/preview"),
        ("POST", PRESET),
        ("POST", PRESET_PREVIEW),
        ("DELETE", "/api/local-data"),
    ] {
        let req = Request::builder()
            .method(method)
            .uri(uri)
            .header("content-type", "application/json")
            .header("origin", "https://foreign.example")
            .body(Body::from("{}"))
            .unwrap();
        assert_eq!(
            api.clone().oneshot(req).await.unwrap().status(),
            StatusCode::FORBIDDEN,
            "{method} {uri}"
        );
    }
    assert_eq!(docs(&app.store), before);
    assert_eq!(subscriber.try_recv(), Err(TryRecvError::Empty));
    let req = Request::builder()
        .uri(GROUPS)
        .header("origin", format!("http://127.0.0.1:{}", app.port))
        .body(Body::empty())
        .unwrap();
    assert_eq!(api.oneshot(req).await.unwrap().status(), StatusCode::OK);
}
