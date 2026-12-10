use crate::{CodecError, Decision, Question, QuestionOption};
use serde_json::Value;

pub(crate) const MAX_QUESTIONS: usize = 16;
const MAX_OPTIONS: usize = 32;
/// Bound the combined UTF-8 text in one pending question set and in one submitted answer set.
const MAX_QUESTION_BYTES: usize = 16 * 1024;
const MAX_ANSWER_BYTES: usize = 16 * 1024;

impl Decision {
    /// Check before consuming the pending request. Diagnostics never quote submitted values.
    pub fn validate_questions(&self, questions: &[Question]) -> Result<(), CodecError> {
        let invalid = |reason: String| {
            let expected = questions.iter().map(|q| q.id.as_str()).collect::<Vec<_>>();
            CodecError::InvalidAnswer(format!(
                "{reason}; expected question ids: [{}]",
                expected.join(", ")
            ))
        };
        let answers = match self {
            Self::Answer { .. } if questions.is_empty() => {
                return Err(invalid("this request has no questions".into()));
            }
            Self::Answer { answers } => answers,
            Self::Select { .. } if !questions.is_empty() => {
                return Err(invalid("use an answer for a question request".into()));
            }
            _ => return Ok(()),
        };
        let missing: Vec<_> = questions
            .iter()
            .filter(|q| !answers.contains_key(&q.id))
            .map(|q| q.id.as_str())
            .collect();
        let unknown: Vec<_> = answers
            .keys()
            .map(String::as_str)
            .filter(|id| !questions.iter().any(|q| q.id == *id))
            .collect();
        if !missing.is_empty() || !unknown.is_empty() {
            return Err(invalid(format!(
                "missing ids: [{}]; unknown ids: [{}]",
                missing.join(", "),
                unknown.join(", ")
            )));
        }
        let mut bytes = 0;
        for q in questions {
            let values = &answers[&q.id];
            if values.is_empty() || (!q.multi_select && values.len() != 1) {
                return Err(invalid(format!("wrong number of answers for {}", q.id)));
            }
            for value in values {
                bytes += value.len();
                if bytes > MAX_ANSWER_BYTES {
                    return Err(invalid(format!("answers exceed {MAX_ANSWER_BYTES} bytes")));
                }
                if value.trim().is_empty() {
                    return Err(invalid(format!("empty answer for {}", q.id)));
                }
                if !q.allow_other
                    && !q.options.is_empty()
                    && !q.options.iter().any(|o| o.label == *value)
                {
                    return Err(invalid(format!("choose an offered label for {}", q.id)));
                }
            }
        }
        Ok(())
    }
}

pub(crate) enum QuestionFormat {
    Codex,
    Claude,
}

/// Refuse the whole set if any item is unusable. Dropping individual items would silently
/// change what the provider asked, or overwrite an answer under a duplicate provider key.
pub(crate) fn parse_questions(input: &Value, format: QuestionFormat) -> Option<Vec<Question>> {
    let items = input.get("questions")?.as_array()?;
    if items.is_empty() || items.len() > MAX_QUESTIONS {
        return None;
    }
    let mut questions: Vec<Question> = Vec::with_capacity(items.len());
    let mut remaining = MAX_QUESTION_BYTES;
    for (index, item) in items.iter().enumerate() {
        let prompt = item.get("question")?.as_str()?;
        let boolean = |key| item.get(key).map_or(Some(false), Value::as_bool);
        let (id, header, multi_select, allow_other, secret) = match format {
            QuestionFormat::Codex => (
                item.get("id")?.as_str()?.to_owned(),
                item.get("header")?.as_str()?,
                false,
                boolean("isOther")?,
                boolean("isSecret")?,
            ),
            QuestionFormat::Claude => {
                if questions.iter().any(|q| q.question == prompt) {
                    return None;
                }
                (
                    format!("q{}", index + 1),
                    item.get("header").map_or(Some(""), Value::as_str)?,
                    boolean("multiSelect")?,
                    true,
                    false,
                )
            }
        };
        if id.trim().is_empty() || prompt.trim().is_empty() || questions.iter().any(|q| q.id == id)
        {
            return None;
        }
        remaining = remaining.checked_sub(id.len() + header.len() + prompt.len())?;
        let mut options = Vec::new();
        if let Some(raw) = item.get("options").filter(|v| !v.is_null()) {
            let raw = raw.as_array()?;
            if raw.len() > MAX_OPTIONS {
                return None;
            }
            for option in raw {
                let label = option.get("label")?.as_str()?;
                let description = option.get("description")?.as_str()?;
                if label.trim().is_empty() {
                    return None;
                }
                remaining = remaining.checked_sub(label.len() + description.len())?;
                options.push(QuestionOption {
                    label: label.into(),
                    description: description.into(),
                });
            }
        }
        questions.push(Question {
            id,
            header: header.into(),
            question: prompt.into(),
            options,
            multi_select,
            allow_other,
            secret,
        });
    }
    Some(questions)
}
