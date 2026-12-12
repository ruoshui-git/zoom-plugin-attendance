use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{HashMap, HashSet};

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub(crate) struct RosterGroup {
    pub code: String,
    pub name: String,
}

pub(crate) const PROFILE_GROUP_FIELDS: [&str; 2] = ["includedSubgroups", "groupSortOrder"];
pub(crate) const UNGROUPED: &str = "__UNGROUPED__";

pub(crate) fn group_identity(code: &str) -> Option<&str> {
    let code = code.trim();
    (!code.is_empty() && code != UNGROUPED).then_some(code)
}

pub(crate) fn exact_pattern_code(pattern: &str) -> Option<&str> {
    group_identity(pattern).filter(|code| !code.contains('*'))
}

fn is_clear_token(code: &str) -> bool {
    matches!(
        code.trim().to_lowercase().as_str(),
        "__ungrouped__" | "未分组" | "ungrouped"
    )
}

fn is_control_or_line_break(ch: char) -> bool {
    ch.is_control() || matches!(ch, '\u{2028}' | '\u{2029}')
}

pub(crate) fn validate_code(code: &str) -> Result<&str, &'static str> {
    let trimmed = code.trim();
    if !(1..=32).contains(&trimmed.chars().count()) {
        return Err("group code must have 1–32 characters");
    }
    if code.chars().any(is_control_or_line_break)
        || trimmed.contains(['*', ',', '，', '、', ';', '；'])
    {
        return Err("group code contains a wildcard, separator, line break or control character");
    }
    if is_clear_token(trimmed) {
        return Err("group code is reserved for Ungrouped");
    }
    Ok(trimmed)
}

pub(crate) fn validate_name(name: &str) -> Result<&str, &'static str> {
    let trimmed = name.trim();
    if trimmed.chars().count() > 80 || name.chars().any(is_control_or_line_break) {
        return Err(
            "group name must have at most 80 characters and no line breaks or control characters",
        );
    }
    Ok(trimmed)
}

#[cfg(test)]
fn legacy_code_flags(groups: &[RosterGroup]) -> HashSet<&str> {
    let mut counts = HashMap::new();
    for group in groups {
        *counts.entry(group.code.trim().to_lowercase()).or_insert(0) += 1;
    }
    groups
        .iter()
        .map(|group| group.code.trim())
        .filter(|code| validate_code(code).is_err() || counts[&code.to_lowercase()] > 1)
        .collect()
}

/// Backups may carry legacy codes, but they must have unambiguous exact identities.
pub(crate) fn read_groups(value: &Value) -> Result<Vec<RosterGroup>, String> {
    let groups = Vec::<RosterGroup>::deserialize(value)
        .map_err(|error| format!("invalid rosterGroups data: {error}"))?;
    let mut codes = HashSet::new();
    for group in &groups {
        let code = group_identity(&group.code).ok_or("a group must have a non-empty code")?;
        if !codes.insert(code) {
            return Err(format!("duplicate group code: {code}"));
        }
    }
    Ok(groups)
}

pub(crate) fn incoming_groups(body: &Value) -> Result<Vec<RosterGroup>, String> {
    let mut groups = body
        .get("rosterGroups")
        .map_or_else(|| Ok(Vec::new()), read_groups)?;
    for group in &mut groups {
        group.name = validate_name(&group.name)?.into();
    }
    Ok(groups)
}

pub(crate) struct GroupCodes {
    exact: HashSet<String>,
    lowercase: HashSet<String>,
}

impl GroupCodes {
    pub(crate) fn new(groups: &[RosterGroup]) -> Self {
        Self {
            exact: groups
                .iter()
                .map(|group| group.code.trim().to_owned())
                .collect(),
            lowercase: groups
                .iter()
                .map(|group| group.code.trim().to_lowercase())
                .collect(),
        }
    }

    pub(crate) fn reference(&mut self, raw: &str) -> Result<String, String> {
        let code = raw.trim();
        if self.exact.contains(code) {
            return Ok(code.into());
        }
        let code = validate_code(raw).map_err(|error| format!("{code}: {error}"))?;
        if !self.lowercase.insert(code.to_lowercase()) {
            return Err(format!(
                "group code already exists with different casing: {code}"
            ));
        }
        self.exact.insert(code.into());
        Ok(code.into())
    }

    pub(crate) fn roster_group(&mut self, raw: &str) -> Result<String, String> {
        if group_identity(raw).is_none() {
            Ok(String::new())
        } else {
            self.reference(raw)
        }
    }

    pub(crate) fn roster_csv_group(&mut self, raw: &str) -> Result<Option<String>, String> {
        let code = raw.trim();
        if code.is_empty() {
            Ok(None)
        } else if is_clear_token(code) && !self.exact.contains(code) {
            Ok(Some(String::new()))
        } else {
            self.reference(raw).map(Some)
        }
    }
}

/// Validate only new references and leave existing token strings and unrelated JSON fields intact.
pub(crate) fn normalize_references(
    key: &str,
    value: &mut Value,
    previous: &Value,
    codes: &mut GroupCodes,
) -> Result<(), String> {
    let id = if key == "roster" { "personId" } else { "id" };
    let previous: HashMap<_, _> = previous
        .as_array()
        .into_iter()
        .flatten()
        .map(|row| (row[id].to_string(), row))
        .collect();
    for row in value.as_array_mut().into_iter().flatten() {
        let old = previous
            .get(&row[id].to_string())
            .copied()
            .unwrap_or(&Value::Null);
        if key == "roster" {
            if let Some(group) = row["group"]
                .as_str()
                .filter(|_| row["group"] != old["group"])
            {
                row["group"] = Value::from(codes.roster_group(group)?);
            }
            continue;
        }
        for field in PROFILE_GROUP_FIELDS {
            let Some(patterns) = row.get_mut(field).and_then(Value::as_array_mut) else {
                continue;
            };
            for pattern in patterns {
                if old[field]
                    .as_array()
                    .is_some_and(|old| old.contains(pattern))
                {
                    continue;
                }
                let Some(raw) = pattern.as_str() else {
                    continue;
                };
                let normalized = if raw.contains('*') {
                    if raw.contains(',') || raw.chars().any(is_control_or_line_break) {
                        return Err(format!("invalid wildcard pattern: {raw}"));
                    }
                    raw.trim().to_owned()
                } else {
                    codes.reference(raw)?
                };
                *pattern = Value::from(normalized);
            }
        }
    }
    Ok(())
}

/// Fill the groups list while leaving the source JSON and pre-existing groups intact.
pub(crate) fn ensure_groups(
    roster: &Value,
    profiles: &Value,
    groups: &mut Vec<RosterGroup>,
) -> bool {
    let roster_codes = roster
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|person| group_identity(person["group"].as_str()?));
    let profile_codes = profiles
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|profile| {
            PROFILE_GROUP_FIELDS.into_iter().flat_map(|field| {
                profile[field]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|pattern| exact_pattern_code(pattern.as_str()?))
            })
        });
    let mut existing: HashSet<String> = groups
        .iter()
        .map(|group| group.code.trim().into())
        .collect();
    let previous_len = groups.len();
    for code in roster_codes.chain(profile_codes) {
        if existing.insert(code.into()) {
            groups.push(RosterGroup {
                code: code.into(),
                name: String::new(),
            });
        }
    }
    groups.len() != previous_len
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn validates_new_codes_and_names() {
        assert_eq!(validate_code(" A 组 "), Ok("A 组"));
        assert!(validate_code(&"学".repeat(32)).is_ok());
        assert!(validate_code(&"学".repeat(33)).is_err());
        for code in [
            "",
            " a\t",
            "a\u{2028}b",
            "x*",
            "a,b",
            "a，b",
            "a、b",
            "a;b",
            "a；b",
            "__ungrouped__",
            "未分组",
            "UNGROUPED",
        ] {
            assert!(validate_code(code).is_err(), "{code:?}");
        }
        assert_eq!(validate_name("  "), Ok(""));
        assert_eq!(validate_name(" 行政人员 "), Ok("行政人员"));
        assert!(validate_name(&"名".repeat(80)).is_ok());
        assert!(validate_name(&"名".repeat(81)).is_err());
        assert!(validate_name("line\n").is_err());
        assert!(validate_name("line\u{2029}name").is_err());
    }

    #[test]
    fn migration_keeps_legacy_source_values_and_is_idempotent() {
        let roster = json!([
            {"group":" A "}, {"group":"Staff"}, {"group":"staff"}, {"group":"a,b"},
            {"group":"x*"}, {"group":"__UNGROUPED__"}, {"group":""}, {"group":"  "}
        ]);
        let profiles = json!([{
            "includedSubgroups":[" A ", "Staff*", "Profile-only", "__UNGROUPED__"],
            "groupSortOrder":[" SORT ", "x*", "a,b"]
        }]);
        let original = (roster.clone(), profiles.clone());
        let mut groups = vec![RosterGroup {
            code: " A ".into(),
            name: "Named A".into(),
        }];
        assert!(ensure_groups(&roster, &profiles, &mut groups));
        assert_eq!(
            groups
                .iter()
                .map(|group| group.code.as_str())
                .collect::<Vec<_>>(),
            [" A ", "Staff", "staff", "a,b", "x*", "Profile-only", "SORT"]
        );
        assert_eq!(groups[0].name, "Named A");
        assert!(groups[1..].iter().all(|group| group.name.is_empty()));
        assert_eq!(
            legacy_code_flags(&groups),
            HashSet::from(["Staff", "staff", "a,b", "x*"])
        );
        assert!(!ensure_groups(&roster, &profiles, &mut groups));
        assert_eq!((roster, profiles), original);
    }
}
