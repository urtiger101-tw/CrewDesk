use super::types::*;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

pub(super) fn estimate_tokens(text: &str) -> u64 {
    let cjk = text
        .chars()
        .filter(|c| ('\u{3400}'..='\u{9fff}').contains(c) || ('\u{f900}'..='\u{faff}').contains(c))
        .count() as u64;
    cjk + (text.chars().count() as u64 - cjk).div_ceil(4)
}

fn terms(text: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for word in text
        .split(|c: char| !c.is_alphanumeric() && c != '_')
        .filter(|s| !s.is_empty())
    {
        let word = word.to_lowercase();
        let cjk: Vec<_> = word
            .chars()
            .filter(|c| ('\u{3400}'..='\u{9fff}').contains(c))
            .collect();
        if cjk.len() > 1 {
            for pair in cjk.windows(2) {
                out.insert(pair.iter().collect());
            }
        }
        out.insert(word);
    }
    out
}

fn score(query: &str, text: &str) -> f64 {
    let wanted = terms(query);
    wanted.intersection(&terms(text)).count() as f64
}

pub(super) fn secret(text: &str) -> bool {
    let lower = text.to_lowercase();
    [
        "-----begin",
        "github_pat_",
        "ghp_",
        "bearer ",
        "password=",
        "password:",
        "api_key=",
        "api_key:",
        "token=",
        "token:",
        "secret=",
        "密碼=",
    ]
    .iter()
    .any(|s| lower.contains(s))
        || crate::collab::policy::sk_key_like(&lower)
}

pub(super) fn result(input: &Input) -> (Value, Vec<String>) {
    let reason = vec!["deterministic local rules; advisory only".into()];
    let value = match input {
        Input::Route(i) => {
            let eligible = i.eligible();
            let failures = i
                .steps
                .iter()
                .rev()
                .take_while(|s| s.failed == Some(true))
                .count();
            let failed_commands: Vec<_> = i
                .steps
                .iter()
                .rev()
                .take(6)
                .filter(|s| s.failed == Some(true))
                .map(|s| s.command.split_whitespace().collect::<Vec<_>>().join(" "))
                .collect();
            let repeated =
                failed_commands.iter().collect::<BTreeSet<_>>().len() < failed_commands.len();
            let task = i.task.to_lowercase();
            let hard = [
                "design",
                "architect",
                "refactor",
                "debug",
                "security",
                "concurr",
                "performance",
                "migration",
                "root cause",
                "設計",
                "架構",
                "除錯",
                "安全",
                "效能",
                "重構",
            ]
            .iter()
            .any(|term| task.contains(term))
                || task.chars().count() > 600;
            let level = if failures >= 3 || repeated {
                4
            } else if failures >= 2 || hard {
                2
            } else {
                1
            };
            let model = if eligible.first().unwrap().tier == eligible.last().unwrap().tier {
                eligible[0]
            } else if level >= 3 {
                eligible[eligible.len() - 1]
            } else if level >= 2 {
                eligible[(eligible.len() - 1) / 2]
            } else {
                eligible[0]
            };
            let wanted = ["low", "medium", "high", "xhigh", "max"][level];
            let wanted_index = EFFORTS.iter().position(|e| *e == wanted).unwrap();
            let effort = model
                .efforts
                .iter()
                .min_by_key(|e| {
                    EFFORTS
                        .iter()
                        .position(|known| *known == e.as_str())
                        .unwrap()
                        .abs_diff(wanted_index)
                })
                .unwrap();
            json!({"model":model.id,"effort":effort,"fallbackChain":eligible.iter().filter(|m|m.tier>model.tier).map(|m|m.id.clone()).collect::<Vec<_>>(),"modelProbabilities":null,"effortProbabilities":null})
        }
        Input::Skills(i) => {
            let mut ranked: Vec<_> = i
                .catalog
                .iter()
                .filter_map(|s| {
                    let forced = i.task.split_whitespace().any(|w| {
                        w.trim_matches(|c: char| {
                            !c.is_alphanumeric() && c != '/' && c != '-' && c != ':'
                        }) == format!("/{}", s.name)
                            || (s.name.contains(['-', ':']) && w == s.name)
                    });
                    let rank = score(&i.task, &format!("{} {}", s.name, s.description));
                    (forced || rank > 0.0).then_some((s, forced, rank))
                })
                .collect();
            ranked.sort_by(|a, b| {
                b.1.cmp(&a.1)
                    .then_with(|| b.2.total_cmp(&a.2))
                    .then_with(|| a.0.name.cmp(&b.0.name))
            });
            json!({"selected":ranked.into_iter().take(i.max_skills).map(|(s,forced,_)| json!({"name":s.name,"path":s.path,"probability":null,"reason":if forced {"forced"} else {"lexical"}})).collect::<Vec<_>>(),"considered":i.catalog.len()})
        }
        Input::Retrieve(i) => {
            let mut ranked: Vec<_> = i
                .candidates
                .iter()
                .map(|c| {
                    (
                        c,
                        c.score.unwrap_or_else(|| {
                            score(&i.query, &format!("{} {}", c.source, c.text))
                        }),
                    )
                })
                .filter(|(_, s)| *s > 0.0)
                .collect();
            ranked.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.id.cmp(&b.0.id)));
            let top = ranked.first().map_or(0.0, |(_, s)| *s);
            let mut used = 0;
            let mut chunks = Vec::new();
            for (c, s) in ranked {
                let count = estimate_tokens(&c.text);
                if s < top * 0.3 || count > i.budget_tokens - used || chunks.len() >= 6 {
                    continue;
                }
                used += count;
                chunks.push(json!({"id":c.id,"source":c.source,"startLine":c.start_line,"endLine":c.end_line,"text":c.text,"probability":null}));
            }
            json!({"needed":i.force || !chunks.is_empty(),"chunks":chunks,"tokens":used,"considered":i.candidates.len()})
        }
        Input::Recall(i) => {
            let mut ranked: Vec<_> = i
                .memories
                .iter()
                .filter(|m| !secret(&m.text))
                .map(|m| (m, m.score.unwrap_or_else(|| score(&i.query, &m.text))))
                .filter(|(_, s)| *s > 0.0)
                .collect();
            ranked.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.id.cmp(&b.0.id)));
            let top = ranked.first().map_or(0.0, |(_, s)| *s);
            json!({"memories":ranked.into_iter().filter(|(_,s)|*s>=top*0.5).take(i.limit).map(|(m,_)|json!({"id":m.id,"type":m.r#type,"text":m.text,"probability":null})).collect::<Vec<_>>(),"considered":i.memories.len()})
        }
        Input::Write(i) => {
            let observation = i.observation.trim();
            let lower = observation.to_lowercase();
            let durable = [
                "remember",
                "always",
                "never",
                "prefer",
                "from now on",
                "記住",
                "以後",
                "總是",
                "不要",
                "偏好",
            ]
            .iter()
            .any(|term| lower.contains(term));
            let duplicate = i.memories.iter().any(|m| m.text.trim() == observation);
            let skip = secret(observation) || !durable || duplicate;
            let target = if skip {
                None
            } else {
                let observed_terms = terms(observation);
                i.memories
                    .iter()
                    .filter(|memory| !secret(&memory.text))
                    .map(|memory| {
                        let stored_terms = terms(&memory.text);
                        let shared = observed_terms.intersection(&stored_terms).count();
                        let total = observed_terms.union(&stored_terms).count();
                        let similarity = shared as f64 / total.max(1) as f64;
                        (memory, similarity)
                    })
                    .filter(|(_, similarity)| *similarity >= 0.8)
                    .max_by(|a, b| a.1.total_cmp(&b.1).then_with(|| b.0.id.cmp(&a.0.id)))
                    .map(|(memory, _)| memory)
            };
            let kind = i.r#type.as_deref().unwrap_or(
                if lower.contains("http://") || lower.contains("https://") {
                    "reference"
                } else if lower.contains("always")
                    || lower.contains("never")
                    || lower.contains("不要")
                {
                    "feedback"
                } else {
                    "user"
                },
            );
            json!({"action":if skip {"skip"} else if target.is_some() {"update"} else {"save_new"},"type":kind,"targetId":target.map(|memory|&memory.id),"text":if secret(observation) {Value::Null} else {json!(observation)},"applied":false,"memory":null})
        }
        Input::Compress(i) => {
            let before: u64 = i.segments.iter().map(|s| s.tokens.unwrap()).sum();
            let compact = i.force || u128::from(before) * 10 >= u128::from(i.window) * 6;
            let newest = i.segments.iter().map(|s| s.turn).max().unwrap_or(0);
            let mut actions = BTreeMap::<String, String>::new();
            let mut segments = Vec::new();
            for s in &i.segments {
                let eligible = compact
                    && !s.pinned
                    && s.role != "system"
                    && s.role != "user"
                    && newest.saturating_sub(s.turn) >= 2;
                let drop = eligible && s.role == "tool" && newest.saturating_sub(s.turn) >= 6;
                let mut proposed = s.clone();
                let mut action = if drop { "drop" } else { "keep" };
                if eligible && !drop && s.text.chars().count() > 400 {
                    let head: String = s.text.chars().take(240).collect();
                    let tail: String = s
                        .text
                        .chars()
                        .rev()
                        .take(120)
                        .collect::<Vec<_>>()
                        .into_iter()
                        .rev()
                        .collect();
                    let text = format!("[extractive summary] {head}…{tail}");
                    let tokens = estimate_tokens(&text);
                    if tokens < s.tokens.unwrap() {
                        proposed.text = text;
                        proposed.tokens = Some(tokens);
                        action = "summarize";
                    }
                }
                if compact {
                    actions.insert(s.id.clone(), action.into());
                }
                if !drop {
                    segments.push(proposed);
                }
            }
            let after: u64 = segments.iter().map(|s| s.tokens.unwrap()).sum();
            json!({"compact":compact,"actions":actions,"segments":if compact {json!(segments)} else {Value::Null},"tokensBefore":before,"tokensAfter":after,"ratioAfter":after as f64/i.window as f64})
        }
    };
    (value, reason)
}
