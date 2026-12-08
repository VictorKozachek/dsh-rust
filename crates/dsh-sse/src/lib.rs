//! # dsh-sse — инкрементальный парсер Server-Sent Events
//!
//! Общий крейт для провайдера LLM и клиента протокола.
//!
//! Провайдер получает поток байт, который может быть разрезан в произвольном месте — посреди строки,
//! посреди UTF-8-символа. Парсер копит незавершённую строку и отдаёт события только целиком,
//! поэтому вызывающей стороне не нужно думать о границах чанков.
//!
//! Формат: поля `data`, `event`, `id`, комментарии (`:`), пустая строка — конец события
//! (спецификация WHATWG HTML, раздел «Server-sent events»).

#![forbid(unsafe_code)]
#![deny(missing_docs)]

/// Одно завершённое SSE-событие.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SseEvent {
    /// Значение поля `id` (порядковый номер события), если провайдер его прислал.
    pub id: Option<String>,
    /// Значение поля `event` (имя события), если провайдер его прислал.
    pub event: Option<String>,
    /// Склеенные строки `data` (без завершающего перевода строки).
    pub data: String,
}

impl SseEvent {
    /// Данные события, если они непустые.
    #[must_use]
    pub fn data(&self) -> Option<&str> {
        if self.data.is_empty() {
            None
        } else {
            Some(self.data.as_str())
        }
    }

    /// Признак терминального маркера `[DONE]` (используется OpenAI-совместимыми провайдерами).
    #[must_use]
    pub fn is_done_marker(&self) -> bool {
        self.data.trim() == "[DONE]"
    }
}

/// Разборщик SSE-потока.
///
/// ```
/// use dsh_sse::SseParser;
///
/// let mut parser = SseParser::new();
/// assert!(parser.push(b"data: {\"a\":1}").is_empty());
/// let events = parser.push(b"\n\n");
/// assert_eq!(events.len(), 1);
/// assert_eq!(events[0].data, "{\"a\":1}");
/// ```
#[derive(Debug, Default)]
pub struct SseParser {
    /// Байты, не образовавшие целую строку.
    pending: Vec<u8>,
    /// Накопленные строки `data` текущего события.
    data: String,
    /// Имя текущего события.
    event: Option<String>,
    /// Идентификатор текущего события.
    id: Option<String>,
}

impl SseParser {
    /// Создать пустой парсер.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Принять очередной кусок потока и вернуть все завершённые события.
    pub fn push(&mut self, chunk: &[u8]) -> Vec<SseEvent> {
        self.pending.extend_from_slice(chunk);
        let mut completed = Vec::new();

        while let Some(position) = self.pending.iter().position(|byte| *byte == b'\n') {
            let mut line: Vec<u8> = self.pending.drain(..=position).collect();
            line.pop(); // перевод строки
            if line.last() == Some(&b'\r') {
                line.pop();
            }
            // Строка отрезана по `\n`, значит она целиком декодируется как UTF-8
            // (провайдер присылает корректный UTF-8); невалидные байты заменяются.
            let line = String::from_utf8_lossy(&line).into_owned();
            self.process_line(&line, &mut completed);
        }

        completed
    }

    /// Завершить поток: отдать событие, накопленное без финальной пустой строки.
    pub fn finish(&mut self) -> Option<SseEvent> {
        if !self.pending.is_empty() {
            let tail = std::mem::take(&mut self.pending);
            let line = String::from_utf8_lossy(&tail).into_owned();
            let mut completed = Vec::new();
            self.process_line(&line, &mut completed);
            if let Some(event) = completed.pop() {
                return Some(event);
            }
        }
        self.dispatch()
    }

    /// Обработать одну строку потока.
    fn process_line(&mut self, line: &str, completed: &mut Vec<SseEvent>) {
        if line.is_empty() {
            if let Some(event) = self.dispatch() {
                completed.push(event);
            }
            return;
        }
        if line.starts_with(':') {
            // Комментарий (heartbeat): `: ping`.
            return;
        }
        let (field, value) = match line.split_once(':') {
            Some((field, value)) => (field, value.strip_prefix(' ').unwrap_or(value)),
            None => (line, ""),
        };
        match field {
            "data" => {
                self.data.push_str(value);
                self.data.push('\n');
            }
            "event" => self.event = Some(value.to_owned()),
            "id" => self.id = Some(value.to_owned()),
            // `retry` и неизвестные поля по спецификации игнорируются.
            _ => {}
        }
    }

    /// Собрать текущее событие и очистить состояние.
    fn dispatch(&mut self) -> Option<SseEvent> {
        if self.data.is_empty() {
            self.event = None;
            self.id = None;
            return None;
        }
        let mut data = std::mem::take(&mut self.data);
        if data.ends_with('\n') {
            data.pop();
        }
        let event = SseEvent {
            id: self.id.take(),
            event: self.event.take(),
            data,
        };
        Some(event)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_single_event() {
        let mut parser = SseParser::new();
        let events = parser.push(b"data: hello\n\n");
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].data, "hello");
        assert!(events[0].event.is_none());
    }

    #[test]
    fn event_split_across_chunks_is_buffered() {
        let mut parser = SseParser::new();
        assert!(parser.push(b"data: hel").is_empty());
        assert!(parser.push(b"lo\n").is_empty());
        let events = parser.push(b"\n");
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].data, "hello");
    }

    #[test]
    fn multi_line_data_is_joined_with_newline() {
        let mut parser = SseParser::new();
        let events = parser.push(b"data: a\ndata: b\ndata: c\n\n");
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].data, "a\nb\nc");
    }

    #[test]
    fn parses_event_and_id_fields() {
        let mut parser = SseParser::new();
        let events = parser.push(b"id: 42\nevent: chunk\ndata: x\n\n");
        assert_eq!(events[0].id.as_deref(), Some("42"));
        assert_eq!(events[0].event.as_deref(), Some("chunk"));
        assert_eq!(events[0].data, "x");
    }

    #[test]
    fn ignores_comments_and_unknown_fields() {
        let mut parser = SseParser::new();
        let events = parser.push(b": ping\nretry: 1000\nfoo: bar\ndata: ok\n\n");
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].data, "ok");
    }

    #[test]
    fn crlf_line_endings_are_supported() {
        let mut parser = SseParser::new();
        let events = parser.push(b"data: a\r\n\r\n");
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].data, "a");
    }

    #[test]
    fn handles_json_split_mid_line() {
        let mut parser = SseParser::new();
        let json = br#"{"choices":[{"delta":{"content":"hi"}}]}"#;
        for byte in b"data: ".iter().chain(json.iter()) {
            parser.push(&[*byte]);
        }
        let events = parser.push(b"\n\n");
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].data.as_bytes(), json);
    }

    #[test]
    fn detects_done_marker() {
        let mut parser = SseParser::new();
        let events = parser.push(b"data: [DONE]\n\n");
        assert!(events[0].is_done_marker());
    }

    #[test]
    fn finish_dispatches_unterminated_event() {
        let mut parser = SseParser::new();
        assert!(parser.push(b"data: tail").is_empty());
        let event = parser.finish().expect("хвост без пустой строки");
        assert_eq!(event.data, "tail");
    }

    #[test]
    fn empty_lines_without_data_do_not_produce_events() {
        let mut parser = SseParser::new();
        assert!(parser.push(b"\n\n\n").is_empty());
        assert!(parser.finish().is_none());
    }
}
