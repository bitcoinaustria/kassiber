//! Split inline reasoning once per provider round. The stream, saved answer
//! and continuation fingerprint must all use the same visible text.

#[derive(Default)]
pub(super) struct ThinkParser {
    thinking: bool,
    pending: String,
}

impl ThinkParser {
    pub fn plain(&self, chunk: &str) -> bool {
        !self.thinking && self.pending.is_empty() && !chunk.contains('<')
    }

    pub fn feed<E>(
        &mut self,
        chunk: &str,
        mut emit: impl FnMut(bool, &str) -> Result<(), E>,
    ) -> Result<(), E> {
        let joined;
        let mut rest = if self.pending.is_empty() {
            chunk
        } else {
            joined = std::mem::take(&mut self.pending) + chunk;
            &joined
        };
        while !rest.is_empty() {
            let tag = if self.thinking { "</think>" } else { "<think>" };
            if let Some((before, after)) = rest.split_once(tag) {
                if !before.is_empty() {
                    emit(self.thinking, before)?;
                }
                self.thinking = !self.thinking;
                rest = after;
                continue;
            }
            // Only a possible prefix of the next tag waits for another chunk.
            let keep = (1..tag.len())
                .rev()
                .find(|&n| rest.ends_with(&tag[..n]))
                .unwrap_or(0);
            let (now, later) = rest.split_at(rest.len() - keep);
            if !now.is_empty() {
                emit(self.thinking, now)?;
            }
            self.pending.push_str(later);
            break;
        }
        Ok(())
    }

    pub fn finish(self) -> (bool, String) {
        (self.thinking, self.pending)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inline_runs_are_independent_of_chunk_boundaries() {
        let text = "Grüße <think>why</think>€<think>again</think>a <";
        for split in text.char_indices().map(|(i, _)| i) {
            let mut parser = ThinkParser::default();
            let mut runs = Vec::<(bool, String)>::new();
            let mut emit = |thinking, part: &str| {
                if let Some((_, last)) = runs.last_mut().filter(|(t, _)| *t == thinking) {
                    last.push_str(part);
                } else {
                    runs.push((thinking, part.to_owned()));
                }
                Ok::<_, ()>(())
            };
            for chunk in [&text[..split], &text[split..]] {
                parser.feed(chunk, &mut emit).unwrap();
            }
            let (thinking, tail) = parser.finish();
            emit(thinking, &tail).unwrap();
            assert_eq!(
                runs,
                [
                    (false, "Grüße ".into()),
                    (true, "why".into()),
                    (false, "€".into()),
                    (true, "again".into()),
                    (false, "a <".into())
                ]
            );
        }
    }
}
