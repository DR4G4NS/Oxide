use super::{ExecutorState, MAX_TEXT_BUFFER};

impl ExecutorState {
    // UTF-16 is observable between instructions. Most buffers are valid UTF-8
    // and need no second allocation. Only a split pair or a lone printchar
    // surrogate requires retaining the original units alongside the projection.
    pub(crate) fn text_units(&self) -> Vec<u16> {
        self.unpaired_text
            .clone()
            .unwrap_or_else(|| self.text_buffer.encode_utf16().collect())
    }

    fn replace_units(&mut self, units: Vec<u16>) {
        match String::from_utf16(&units) {
            Ok(text) => {
                self.text_buffer = text;
                self.unpaired_text = None;
            }
            Err(_) => {
                self.text_buffer = String::from_utf16_lossy(&units);
                self.unpaired_text = Some(units);
            }
        }
    }

    pub(super) fn text_space(&self) -> usize {
        MAX_TEXT_BUFFER.saturating_sub(self.text_buffer.encode_utf16().count())
    }

    pub(super) fn append_unit(&mut self, unit: u16) {
        if let Some(c) = char::from_u32(u32::from(unit)) {
            self.text_buffer.push(c);
            if let Some(raw) = &mut self.unpaired_text {
                raw.push(unit);
            }
        } else {
            let mut raw = self.text_units();
            raw.push(unit);
            self.replace_units(raw);
        }
    }

    pub(super) fn append_text(&mut self, text: &str) {
        self.text_buffer.push_str(text);
        if let Some(raw) = &mut self.unpaired_text {
            raw.extend(text.encode_utf16());
        }
    }

    pub(super) fn append_object(&mut self, text: &str, space: usize) {
        if text.len() <= space || text.encode_utf16().take(space + 1).count() <= space {
            self.append_text(text);
        } else {
            let mut raw = self.text_units();
            raw.extend(text.encode_utf16().take(space));
            self.replace_units(raw);
        }
    }

    pub(super) fn substitute(&mut self, replacement: impl FnOnce() -> String) {
        let mut raw = self.text_units();
        // Both current profiles consume the first occurrence of the smallest
        // single decimal placeholder, including any inserted by earlier formats.
        let first = raw
            .windows(3)
            .enumerate()
            .filter(|(_, token)| {
                token[0] == b'{' as u16
                    && token[2] == b'}' as u16
                    && (b'0' as u16..=b'9' as u16).contains(&token[1])
            })
            .min_by_key(|(_, token)| token[1]);
        if let Some((start, _)) = first {
            raw.splice(
                start..start + 3,
                replacement()
                    .encode_utf16()
                    .take(MAX_TEXT_BUFFER.saturating_sub(start)),
            );
            raw.truncate(MAX_TEXT_BUFFER);
            self.replace_units(raw);
        }
    }

    pub(super) fn clear_text(&mut self) {
        self.text_buffer.clear();
        self.unpaired_text = None;
    }
}
