use super::{
    api_error, api_origin, config_csv, csv_cells, emit_config_changed, now, App, CsvDialect,
    JsonStatus,
};
use crate::groups::{
    ensure_groups, exact_pattern_code, group_identity, normalize_references, read_groups,
    validate_code, validate_name, GroupCodes, RosterGroup, PROFILE_GROUP_FIELDS,
};
use attend_engine::group_pattern_matches;
use attend_store::Store;
use axum::{
    extract::State,
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy, Deserialize, PartialEq, Serialize)]
struct GroupRevisions {
    groups: u64,
    roster: u64,
    profiles: u64,
}

const GROUP_DOCS: [&str; 3] = ["groups", "roster", "profiles"];

struct GroupConfig {
    revisions: GroupRevisions,
    groups: Vec<RosterGroup>,
    roster: Value,
    profiles: Value,
}

impl GroupConfig {
    fn read(store: &Store) -> anyhow::Result<Self> {
        let [(groups_rev, groups), (roster_rev, roster), (profiles_rev, profiles)] =
            store.get_docs(GROUP_DOCS)?;
        Ok(Self {
            revisions: GroupRevisions {
                groups: groups_rev,
                roster: roster_rev,
                profiles: profiles_rev,
            },
            groups: read_groups(&groups).map_err(anyhow::Error::msg)?,
            roster,
            profiles,
        })
    }

    fn check(&self, expected: GroupRevisions) -> Result<(), GroupError> {
        let actual = self.revisions;
        for (key, (want, got)) in GROUP_DOCS.into_iter().zip([
            (expected.groups, actual.groups),
            (expected.roster, actual.roster),
            (expected.profiles, actual.profiles),
        ]) {
            if want != got {
                return Err(GroupError::Stale(key.to_owned(), got));
            }
        }
        Ok(())
    }

    fn commit(self, app: &App) -> Result<Value, GroupError> {
        let docs = [
            ("groups".into(), self.revisions.groups, json!(self.groups)),
            ("roster".into(), self.revisions.roster, self.roster),
            ("profiles".into(), self.revisions.profiles, self.profiles),
        ];
        let revisions = app
            .store
            .put_docs_atomic(&docs, now())?
            .map_err(|(key, revision)| GroupError::Stale(key, revision))?;
        emit_config_changed(app);
        Ok(json!({"revisions": GroupRevisions {
            groups: revisions[0], roster: revisions[1], profiles: revisions[2],
        }}))
    }

    fn group_index(&self, code: &str) -> Result<usize, GroupError> {
        self.groups
            .iter()
            .position(|group| group.code.trim() == code)
            .ok_or(GroupError::NotFound)
    }

    fn rename(&mut self, from: &str, to: &str, name: Option<&str>) -> Result<(), GroupError> {
        let from = from.trim();
        let index = self.group_index(from)?;
        let to = validate_code(to).map_err(GroupError::invalid)?;
        let lower = to.to_lowercase();
        if self
            .groups
            .iter()
            .enumerate()
            .any(|(i, group)| i != index && group.code.trim().to_lowercase() == lower)
        {
            return Err(GroupError::CodeConflict);
        }
        if let Some(name) = name {
            self.groups[index].name = validate_name(name).map_err(GroupError::invalid)?.into();
        }
        if from != to {
            self.groups[index].code = to.into();
            self.cascade(from, Some(to));
        }
        Ok(())
    }

    fn delete(&mut self, code: &str) -> Result<(), GroupError> {
        let code = code.trim();
        let index = self.group_index(code)?;
        let profiles: Vec<_> = profile_rows(&self.profiles)
            .filter(|profile| {
                profile["includedSubgroups"]
                    .as_array()
                    .is_some_and(|entries| {
                        !entries.is_empty()
                            && entries.iter().all(|entry| matches_exact(entry, code))
                    })
            })
            .filter_map(|profile| profile["id"].as_str().map(str::to_owned))
            .collect();
        if !profiles.is_empty() {
            return Err(GroupError::WouldWiden(profiles));
        }
        self.groups.remove(index);
        self.cascade(code, None);
        Ok(())
    }

    fn delete_impact(&self, code: &str) -> DeleteImpact {
        let code = code.trim();
        let mut total = 0;
        let mut inactive = 0;
        for person in self.roster.as_array().into_iter().flatten() {
            if person["group"].as_str().and_then(group_identity) == Some(code) {
                total += 1;
                inactive += usize::from(person["active"] == false);
            }
        }
        let affected = profile_rows(&self.profiles)
            .filter_map(|profile| {
                let patterns = |field: &str| profile[field].as_array().into_iter().flatten();
                let scope = patterns("includedSubgroups").any(|entry| matches_exact(entry, code));
                let sort = patterns("groupSortOrder").any(|entry| matches_exact(entry, code));
                let losses: Vec<_> = PROFILE_GROUP_FIELDS
                    .into_iter()
                    .flat_map(|field| {
                        let mut seen = HashSet::new();
                        patterns(field)
                            .filter_map(Value::as_str)
                            .filter(move |token| {
                                token.contains('*')
                                    && seen.insert(*token)
                                    && group_pattern_matches(token, code)
                            })
                            .map(move |token| PatternLoss {
                                field,
                                token: token.to_owned(),
                            })
                    })
                    .collect();
                if !scope && !sort && losses.is_empty() {
                    return None;
                }
                Some(AffectedProfile {
                    id: profile["id"].as_str()?.to_owned(),
                    name: profile["name"].as_str().unwrap_or_default().to_owned(),
                    scope,
                    sort,
                    losses,
                })
            })
            .collect();
        DeleteImpact {
            total,
            inactive,
            affected,
        }
    }

    fn cascade(&mut self, code: &str, replacement: Option<&str>) {
        for person in self.roster.as_array_mut().into_iter().flatten() {
            if person["group"].as_str().and_then(group_identity) == Some(code) {
                person["group"] = json!(replacement.unwrap_or(""));
            }
        }
        for profile in self.profiles.as_array_mut().into_iter().flatten() {
            for field in PROFILE_GROUP_FIELDS {
                let Some(patterns) = profile.get_mut(field).and_then(Value::as_array_mut) else {
                    continue;
                };
                if let Some(to) = replacement {
                    for entry in patterns
                        .iter_mut()
                        .filter(|entry| matches_exact(entry, code))
                    {
                        *entry = json!(to);
                    }
                } else {
                    patterns.retain(|entry| !matches_exact(entry, code));
                }
            }
        }
    }
}

fn profile_rows(profiles: &Value) -> impl Iterator<Item = &Value> {
    profiles.as_array().into_iter().flatten()
}

fn matches_exact(entry: &Value, code: &str) -> bool {
    entry.as_str().and_then(exact_pattern_code) == Some(code)
}

enum GroupError {
    Invalid(String),
    NotFound,
    CodeConflict,
    WouldWiden(Vec<String>),
    Stale(String, u64),
    Store(anyhow::Error),
}

impl From<anyhow::Error> for GroupError {
    fn from(error: anyhow::Error) -> Self {
        Self::Store(error)
    }
}

impl GroupError {
    fn invalid(message: impl Into<String>) -> Self {
        Self::Invalid(message.into())
    }

    fn response(self) -> Response {
        let (status, body) = match self {
            Self::Invalid(message) => (
                StatusCode::BAD_REQUEST,
                json!({"error":"validation_error","message":message}),
            ),
            Self::NotFound => (StatusCode::NOT_FOUND, json!({"error":"group_not_found"})),
            Self::CodeConflict => (StatusCode::CONFLICT, json!({"error":"code_conflict"})),
            Self::WouldWiden(profiles) => (
                StatusCode::CONFLICT,
                json!({"error":"would_widen_profile","profiles":profiles}),
            ),
            Self::Stale(key, revision) => (
                StatusCode::CONFLICT,
                json!({"error":"stale_revision","key":key,"revision":revision}),
            ),
            Self::Store(error) => return api_error(error),
        };
        (status, Json(body)).into_response()
    }
}

fn mutation_response(result: Result<Value, GroupError>) -> Response {
    match result {
        Ok(value) => Json(value).into_response(),
        Err(error) => error.response(),
    }
}

pub(super) fn migrate_groups(store: &Store) -> anyhow::Result<()> {
    let mut config = GroupConfig::read(store)?;
    if ensure_groups(&config.roster, &config.profiles, &mut config.groups) {
        let result = store.put_docs_checked(
            &[(
                "groups".into(),
                config.revisions.groups,
                json!(config.groups),
            )],
            &[
                ("roster", config.revisions.roster),
                ("profiles", config.revisions.profiles),
            ],
            now(),
        )?;
        if let Err((key, _)) = result {
            anyhow::bail!("{key} changed during group migration");
        }
    }
    Ok(())
}

pub(super) fn save_groups(app: &App, revision: u64, value: &Value) -> Response {
    let store = &app.store;
    mutation_response((|| {
        let (actual, stored) = store.get_doc("groups")?;
        if revision != actual {
            return Err(GroupError::Stale("groups".into(), actual));
        }
        let existing = read_groups(&stored).map_err(anyhow::Error::msg)?;
        let mut groups = read_groups(value).map_err(GroupError::invalid)?;
        let submitted: HashSet<_> = groups.iter().map(|group| group.code.trim()).collect();
        if existing
            .iter()
            .any(|group| !submitted.contains(group.code.trim()))
        {
            return Err(GroupError::invalid(
                "Use the group rename or delete operation to change a group code.",
            ));
        }
        let old: HashMap<_, _> = existing
            .iter()
            .map(|group| (group.code.trim(), group))
            .collect();
        let mut codes = GroupCodes::new(&existing);
        for group in &mut groups {
            if let Some(previous) = old.get(group.code.trim()) {
                group.code.clone_from(&previous.code);
                if group.name == previous.name {
                    continue;
                }
            } else {
                validate_code(&group.code).map_err(GroupError::invalid)?;
                group.code = codes
                    .reference(&group.code)
                    .map_err(|_| GroupError::CodeConflict)?;
            }
            group.name = validate_name(&group.name)
                .map_err(GroupError::invalid)?
                .into();
        }
        let value = json!(groups);
        let revision = store
            .put_doc("groups", revision, &value, now())?
            .map_err(|actual| GroupError::Stale("groups".into(), actual))?;
        emit_config_changed(app);
        Ok(json!({"revision":revision,"value":value}))
    })())
}

pub(super) fn save_group_references(
    app: &App,
    key: &str,
    revision: u64,
    mut value: Value,
) -> Response {
    let store = &app.store;
    let result = (|| -> anyhow::Result<Response> {
        let mut config = GroupConfig::read(store)?;
        let (actual, old, other) = if key == "roster" {
            (
                config.revisions.roster,
                &config.roster,
                ("profiles", config.revisions.profiles),
            )
        } else {
            (
                config.revisions.profiles,
                &config.profiles,
                ("roster", config.revisions.roster),
            )
        };
        let stale = |actual| {
            Json(json!({"error":"stale_revision","revision":actual}))
                .into_response_with_status(StatusCode::CONFLICT)
        };
        if actual != revision {
            return Ok(stale(actual));
        }
        let mut codes = GroupCodes::new(&config.groups);
        if let Err(message) = normalize_references(key, &mut value, old, &mut codes) {
            return Ok(super::preset_validation_error(message));
        }
        let mut docs = vec![(key.to_owned(), revision, value.clone())];
        let mut dependencies = vec![other];
        let (roster, profiles) = if key == "roster" {
            let (revision, aliases) = store.get_doc("aliases")?;
            let ids: HashSet<_> = value
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|person| person["personId"].as_u64())
                .collect();
            let filtered: Vec<_> = aliases
                .as_array()
                .into_iter()
                .flatten()
                .filter(|alias| {
                    alias["personId"]
                        .as_u64()
                        .is_some_and(|id| ids.contains(&id))
                })
                .cloned()
                .collect();
            if aliases != json!(filtered) {
                docs.push(("aliases".into(), revision, json!(filtered)));
            } else {
                dependencies.push(("aliases", revision));
            }
            (&value, &config.profiles)
        } else {
            (&config.roster, &value)
        };
        if ensure_groups(roster, profiles, &mut config.groups) {
            docs.push((
                "groups".into(),
                config.revisions.groups,
                json!(config.groups),
            ));
        } else {
            dependencies.push(("groups", config.revisions.groups));
        }
        Ok(match store.put_docs_checked(&docs, &dependencies, now())? {
            Ok(revisions) => {
                emit_config_changed(app);
                Json(json!({"revision":revisions[0],"value":value})).into_response()
            }
            Err((conflict, actual)) if conflict == key => stale(actual),
            Err((conflict, actual)) => GroupError::Stale(conflict, actual).response(),
        })
    })();
    result.unwrap_or_else(api_error)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RenameGroup {
    from: String,
    to: String,
    name: Option<String>,
    expected_revisions: GroupRevisions,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DeleteGroup {
    code: String,
    expected_revisions: GroupRevisions,
}

pub(super) async fn api_group_rename(
    State(a): State<App>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    if let Some(response) = api_origin(&a, &headers) {
        return response;
    }
    mutation_response((|| {
        let body: RenameGroup =
            serde_json::from_value(body).map_err(|error| GroupError::invalid(error.to_string()))?;
        let mut config = GroupConfig::read(&a.store)?;
        config.check(body.expected_revisions)?;
        config.rename(&body.from, &body.to, body.name.as_deref())?;
        config.commit(&a)
    })())
}

pub(super) async fn api_group_delete(
    State(a): State<App>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    if let Some(response) = api_origin(&a, &headers) {
        return response;
    }
    mutation_response((|| {
        let body: DeleteGroup =
            serde_json::from_value(body).map_err(|error| GroupError::invalid(error.to_string()))?;
        let mut config = GroupConfig::read(&a.store)?;
        config.check(body.expected_revisions)?;
        config.delete(&body.code)?;
        config.commit(&a)
    })())
}

#[derive(Serialize)]
struct DeleteImpact {
    total: usize,
    inactive: usize,
    affected: Vec<AffectedProfile>,
}

#[derive(Serialize)]
struct AffectedProfile {
    id: String,
    name: String,
    scope: bool,
    sort: bool,
    losses: Vec<PatternLoss>,
}

#[derive(Serialize)]
struct PatternLoss {
    field: &'static str,
    token: String,
}

#[derive(Serialize)]
struct CsvChange {
    row: usize,
    action: &'static str,
    code: String,
    before: Option<RosterGroup>,
    after: Option<RosterGroup>,
    notes: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    impact: Option<DeleteImpact>,
}

fn csv_plan(config: &mut GroupConfig, body: &Value) -> Result<Vec<CsvChange>, GroupError> {
    let csv = config_csv(body).map_err(GroupError::invalid)?;
    let rows = csv_cells(&csv, CsvDialect::Groups).map_err(GroupError::invalid)?;
    let mut rows = rows.iter().enumerate();
    let Some((_, headers)) = rows.next() else {
        return Err(GroupError::invalid("Missing group CSV headers."));
    };
    let headers: Vec<_> = headers
        .iter()
        .map(|cell| cell.trim().to_lowercase())
        .collect();
    let column = |en, zh| {
        headers
            .iter()
            .position(|header| header == en || header == zh)
    };
    let code_col =
        column("code", "分组代码").ok_or_else(|| GroupError::invalid("Missing code column."))?;
    let name_col =
        column("name", "分组名称").ok_or_else(|| GroupError::invalid("Missing name column."))?;
    let delete_col = column("delete", "删除");

    let existing = config.groups.clone();
    let mut by_code = HashMap::new();
    let mut by_lowercase: HashMap<_, Vec<_>> = HashMap::new();
    for group in &existing {
        let code = group.code.trim();
        by_code.insert(code, group);
        by_lowercase
            .entry(code.to_lowercase())
            .or_default()
            .push(group);
    }
    let mut seen_existing = HashSet::new();
    let mut seen_new = HashSet::new();
    let mut changes = Vec::new();
    for (index, cells) in rows {
        if cells.iter().all(|cell| cell.trim().is_empty()) {
            continue;
        }
        let get = |column| cells.get(column).map(String::as_str).unwrap_or_default();
        let raw = get(code_col);
        let code = raw.trim();
        let lower = code.to_lowercase();
        let mut change = CsvChange {
            row: index + 1,
            action: "Reject",
            code: code.into(),
            before: None,
            after: None,
            notes: String::new(),
            impact: None,
        };
        let result = (|| -> Result<(), String> {
            let group = match (
                by_code.get(code),
                by_lowercase.get(&lower).map(Vec::as_slice),
            ) {
                (Some(exact), _) => Some(*exact),
                (None, Some([unique])) => Some(*unique),
                (None, Some(_)) => {
                    return Err("Group code is ambiguous. Enter the exact code.".into())
                }
                (None, None) => None,
            };
            let first = if let Some(group) = group {
                change.code.clone_from(&group.code);
                change.before = Some(group.clone());
                seen_existing.insert(group.code.trim())
            } else {
                seen_new.insert(lower)
            };
            if !first {
                return Err("Group appears more than once in the import.".into());
            }
            let delete = match delete_col.map_or("", get).trim().to_lowercase().as_str() {
                "yes" | "true" | "1" | "是" => true,
                "" | "no" | "false" | "0" | "否" => false,
                _ => return Err("Invalid delete flag.".into()),
            };
            if delete {
                let group = group.ok_or("Group not found.")?;
                let impact = config.delete_impact(&group.code);
                config.delete(&group.code).map_err(|error| match error {
                    GroupError::WouldWiden(ids) => {
                        let labels = profile_rows(&config.profiles)
                            .filter(|profile| {
                                profile["id"]
                                    .as_str()
                                    .is_some_and(|id| ids.iter().any(|item| item == id))
                            })
                            .filter_map(|profile| {
                                profile["name"]
                                    .as_str()
                                    .filter(|name| !name.is_empty())
                                    .or_else(|| profile["id"].as_str())
                            })
                            .collect::<Vec<_>>();
                        format!(
                            "Change these profiles first to keep their group scope: {}.",
                            labels.join(", ")
                        )
                    }
                    _ => "Group not found.".into(),
                })?;
                change.action = "Delete";
                change.impact = Some(impact);
                return Ok(());
            }
            let name = validate_name(get(name_col))?;
            if let Some(group) = group {
                let index = config
                    .group_index(group.code.trim())
                    .map_err(|_| "Group not found.")?;
                let group = &mut config.groups[index];
                if !name.is_empty() {
                    group.name = name.into();
                }
                change.action = "Update";
                change.after = Some(group.clone());
            } else {
                let group = RosterGroup {
                    code: validate_code(raw)?.into(),
                    name: name.into(),
                };
                change.action = "Add";
                change.after = Some(group.clone());
                config.groups.push(group);
            }
            Ok(())
        })();
        if let Err(notes) = result {
            change.notes = notes;
        }
        changes.push(change);
    }
    Ok(changes)
}

pub(super) fn group_csv_preview(store: &Store, body: &Value) -> Response {
    mutation_response((|| {
        let mut config = GroupConfig::read(store)?;
        let changes = csv_plan(&mut config, body)?;
        Ok(json!({"expectedRevisions":config.revisions,"value":config.groups,"changes":changes}))
    })())
}

pub(super) fn group_csv_commit(app: &App, body: &Value) -> Response {
    mutation_response((|| {
        let expected = serde_json::from_value(body["expectedRevisions"].clone())
            .map_err(|error| GroupError::invalid(format!("Invalid expectedRevisions: {error}")))?;
        let mut config = GroupConfig::read(&app.store)?;
        config.check(expected)?;
        let changes = csv_plan(&mut config, body)?;
        if !changes.iter().any(|change| change.action != "Reject") {
            return Err(GroupError::invalid("The CSV has no applicable group rows."));
        }
        config.commit(app)
    })())
}
