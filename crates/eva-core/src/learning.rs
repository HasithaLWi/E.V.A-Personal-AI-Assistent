use crate::config::EvaConfig;
use crate::memory::{BrainStore, WorldFact};
use anyhow::Result;
use chrono::Utc;
use serde_json::json;
use std::path::PathBuf;

/// Lightweight immediate post-turn knowledge extractor & validator.
/// Extracts stable owner preferences, protection hints, and project relationships
/// as `inferred_pending` facts without silently overriding user-verified rules.
pub fn observe_turn(store: &BrainStore, user_text: &str) -> Vec<i64> {
    let mut created_ids = Vec::new();
    let lower = user_text.trim().to_lowercase();
    if lower.len() < 8 {
        return created_ids;
    }

    // Pattern 1: "never close <app>" / "don't close <app>" / "protect <app>"
    for prefix in [
        "never close ",
        "don't close ",
        "dont close ",
        "do not close ",
    ] {
        if let Some(pos) = lower.find(prefix) {
            let rest = user_text[pos + prefix.len()..].trim();
            let raw_candidate = rest
                .split(['.', ',', '\n', ';'])
                .next()
                .unwrap_or("")
                .trim();
            let candidate = strip_trailing_adverbs(raw_candidate);
            if !candidate.is_empty() && candidate.len() <= 48 {
                if let Ok(id) = store.upsert_world_fact(
                    "owner",
                    candidate,
                    "protected_from_auto_close",
                    "true",
                    "observed_statement",
                    0.85,
                    "inferred_pending",
                ) {
                    created_ids.push(id);
                }
            }
        }
    }

    // Pattern 2: "i use <tool> for <purpose>" / "i prefer <tool>"
    if let Some(pos) = lower.find("i prefer ") {
        let rest = user_text[pos + "i prefer ".len()..].trim();
        let pref = rest.split(['.', '\n', '!']).next().unwrap_or("").trim();
        if !pref.is_empty() && pref.len() <= 96 {
            let key = pref
                .split_whitespace()
                .take(3)
                .collect::<Vec<_>>()
                .join("_")
                .to_lowercase();
            if let Ok(id) = store.upsert_world_fact(
                "owner",
                "preference",
                &key,
                pref,
                "observed_statement",
                0.80,
                "inferred_pending",
            ) {
                created_ids.push(id);
            }
        }
    }

    // Pattern 3: "<project> uses <dependency>" (e.g. "ETec uses MySQL" / "ETec uses Java")
    if let Some(pos) = lower.find(" uses ") {
        let left = user_text[..pos].trim();
        let right = user_text[pos + " uses ".len()..].trim();
        let subj = left.split_whitespace().last().unwrap_or("").trim();
        let obj = right
            .split(['.', ',', '\n', '!'])
            .next()
            .unwrap_or("")
            .trim();
        if !subj.is_empty()
            && subj.len() <= 32
            && !obj.is_empty()
            && obj.len() <= 48
            && !matches!(subj.to_lowercase().as_str(), "it" | "this" | "that" | "what")
        {
            if let Ok(id) = store.upsert_world_fact(
                "relationship",
                subj,
                "uses",
                obj,
                "observed_statement",
                0.78,
                "inferred_pending",
            ) {
                created_ids.push(id);
            }
        }
    }

    // Pattern 4: "my name is <X>" / "call me <X>"
    for prefix in ["my name is ", "call me "] {
        if let Some(pos) = lower.find(prefix) {
            let rest = user_text[pos + prefix.len()..].trim();
            let candidate = rest
                .split(['.', ',', '\n', '!', '?'])
                .next()
                .unwrap_or("")
                .trim();
            if !candidate.is_empty() && candidate.len() <= 40 && candidate.split_whitespace().count() <= 3 {
                if let Ok(id) = store.upsert_world_fact(
                    "owner",
                    "user",
                    "name",
                    candidate,
                    "observed_statement",
                    0.90,
                    "inferred_pending",
                ) {
                    created_ids.push(id);
                }
                break;
            }
        }
    }

    // Pattern 5: "my project is <X>" / "i work on <X>" / "working on <X>"
    for prefix in ["my project is ", "i work on ", "i am working on "] {
        if let Some(pos) = lower.find(prefix) {
            let rest = user_text[pos + prefix.len()..].trim();
            let candidate = rest
                .split(['.', ',', '\n', '!'])
                .next()
                .unwrap_or("")
                .trim();
            if !candidate.is_empty() && candidate.len() <= 48 && candidate.split_whitespace().count() <= 4 {
                if let Ok(id) = store.upsert_world_fact(
                    "project",
                    candidate,
                    "status",
                    "active",
                    "observed_statement",
                    0.82,
                    "inferred_pending",
                ) {
                    created_ids.push(id);
                }
                break;
            }
        }
    }

    created_ids
}

fn strip_trailing_adverbs(raw: &str) -> &str {
    let mut s = raw.trim();
    loop {
        let lower = s.to_lowercase();
        let trimmed = [
            " automatically",
            " always",
            " please",
            " by default",
            " right now",
        ]
        .iter()
        .find_map(|suf| {
            if lower.ends_with(suf) {
                Some(s[..s.len() - suf.len()].trim())
            } else {
                None
            }
        });
        match trimmed {
            Some(next) => s = next,
            None => break,
        }
    }
    s
}

/// Records user feedback (good/bad + optional correction) and queues a sanitized
/// training candidate when a correction or approved positive interaction is given.
pub fn record_feedback_and_curate(
    store: &BrainStore,
    conversation_id: Option<i64>,
    prompt: &str,
    rating: &str,
    correction: Option<&str>,
) -> Result<(i64, Option<i64>)> {
    let normalized = match rating.trim().to_lowercase().as_str() {
        "good" | "up" | "+" | "correct" => "good",
        "partial" => "partial",
        _ => "bad",
    };

    let approved_for_training = correction.is_some() || normalized == "good";
    let fb_id = store.record_feedback(
        None,
        conversation_id,
        prompt,
        normalized,
        correction,
        approved_for_training,
    )?;

    let train_id = if approved_for_training {
        let expected = match correction {
            Some(c) => json!({"correction": c, "rating": normalized}),
            None => json!({"rating": normalized}),
        };
        let id = store.queue_training_example(
            prompt,
            "{}",
            &expected.to_string(),
            "user_feedback",
            correction.is_some(),
        )?;
        Some(id)
    } else {
        None
    };

    Ok((fb_id, train_id))
}

/// Writes a human-inspectable snapshot of E.V.A.'s Personal World Model to
/// `D:\PersonalAI\Brain\Memory\world_model.json`.
pub fn export_world_model(cfg: &EvaConfig, store: &BrainStore) -> Result<PathBuf> {
    std::fs::create_dir_all(&cfg.memory_dir)?;
    let verified_facts: Vec<WorldFact> = store.list_world_facts(true)?;
    let all_facts: Vec<WorldFact> = store.list_world_facts(false)?;
    let pending_facts: Vec<WorldFact> = all_facts
        .into_iter()
        .filter(|f| f.approval_status == "inferred_pending")
        .collect();

    let payload = json!({
        "exported_at": Utc::now().to_rfc3339(),
        "projects": store.list_projects()?,
        "protected_apps": store.list_protected_apps()?,
        "verified_facts": verified_facts,
        "pending_facts": pending_facts,
        "skills": store.list_skills()?,
        "latest_work_session": store.latest_work_session()?,
        "stats": store.brain_stats()?,
    });

    let out_path = cfg.memory_dir.join("world_model.json");
    std::fs::write(&out_path, serde_json::to_string_pretty(&payload)?)?;
    Ok(out_path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extractor_records_pending_facts_without_polluting_verified() {
        let store = BrainStore::open_in_memory().unwrap();
        let ids = observe_turn(
            &store,
            "My name is Hasitha. Never close IntelliJ IDEA automatically. Also ETec uses MySQL.",
        );
        assert_eq!(ids.len(), 3);

        let verified = store.list_world_facts(true).unwrap();
        assert_eq!(verified.len(), 0);

        let all = store.list_world_facts(false).unwrap();
        assert_eq!(all.len(), 3);
        assert_eq!(all[0].approval_status, "inferred_pending");

        // Explicit user approval promotes it
        assert!(store.set_world_fact_status(all[0].id, "verified_user").unwrap());
        assert_eq!(store.list_world_facts(true).unwrap().len(), 1);
    }

    #[test]
    fn feedback_curation_records_feedback_and_training_example() {
        let store = BrainStore::open_in_memory().unwrap();
        let (fb_id, train_id) = record_feedback_and_curate(
            &store,
            None,
            "Close background apps",
            "bad",
            Some("Never close IntelliJ IDEA"),
        )
        .unwrap();
        assert!(fb_id > 0);
        assert!(train_id.is_some());
        assert_eq!(store.brain_stats().unwrap().training_examples, 1);
    }
}
