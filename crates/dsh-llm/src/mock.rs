//! `MockProvider` — детерминированный провайдер для тестов и разработки.
//!
//! Отдаёт заранее заданные шаги (последовательности [`LlmEvent`]) и запоминает полученные запросы,
//! чтобы тест мог проверить, что цикл собрал правильное сообщение. Сети не касается.

use std::collections::VecDeque;
use std::sync::Mutex;

use async_trait::async_trait;
use dsh_core::{CoreError, LlmEvent, LlmProvider, LlmRequest, LlmSink, LlmUsage};

/// Провайдер, отдающий подготовленные шаги.
#[derive(Debug, Default)]
pub struct MockProvider {
    steps: Mutex<VecDeque<Vec<LlmEvent>>>,
    requests: Mutex<Vec<LlmRequest>>,
}

impl MockProvider {
    /// Создать провайдер с очередью шагов: каждый вызов `stream` берёт следующий.
    #[must_use]
    pub fn new(steps: Vec<Vec<LlmEvent>>) -> Self {
        Self {
            steps: Mutex::new(steps.into()),
            requests: Mutex::new(Vec::new()),
        }
    }

    /// Запросы, полученные провайдером, в порядке поступления.
    ///
    /// # Panics
    ///
    /// Паникует, если мьютекс отравлен: это признак паники в другом потоке теста.
    #[must_use]
    pub fn requests(&self) -> Vec<LlmRequest> {
        self.requests
            .lock()
            .expect("мьютекс запросов mock-провайдера не должен быть отравлен")
            .clone()
    }

    /// Сколько шагов ещё не отдано.
    #[must_use]
    pub fn remaining_steps(&self) -> usize {
        self.steps
            .lock()
            .map(|steps| steps.len())
            .unwrap_or_default()
    }

    /// Записать запрос, не паникуя при отравленном мьютексе.
    fn record(&self, request: LlmRequest) -> Result<(), CoreError> {
        let mut requests = self
            .requests
            .lock()
            .map_err(|_| CoreError::Provider("mock: мьютекс запросов отравлен".to_owned()))?;
        requests.push(request);
        Ok(())
    }

    /// Взять следующий шаг из очереди.
    fn next_step(&self) -> Result<Vec<LlmEvent>, CoreError> {
        let mut steps = self
            .steps
            .lock()
            .map_err(|_| CoreError::Provider("mock: мьютекс шагов отравлен".to_owned()))?;
        steps
            .pop_front()
            .ok_or_else(|| CoreError::Provider("mock: очередь шагов исчерпана".to_owned()))
    }
}

#[async_trait]
impl LlmProvider for MockProvider {
    async fn stream(
        &self,
        request: LlmRequest,
        sink: &mut dyn LlmSink,
    ) -> Result<LlmUsage, CoreError> {
        self.record(request)?;
        let step = self.next_step()?;

        let mut usage = LlmUsage::default();
        for event in step {
            match &event {
                LlmEvent::Usage(event_usage) => usage = *event_usage,
                LlmEvent::Done {
                    usage: done_usage, ..
                } => usage = *done_usage,
                _ => {}
            }
            sink.on_event(event)?;
        }
        Ok(usage)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_core::{FinishReason, LlmSink, Message, Role};

    #[derive(Default)]
    struct CollectSink {
        events: Vec<LlmEvent>,
    }

    impl LlmSink for CollectSink {
        fn on_event(&mut self, event: LlmEvent) -> Result<(), CoreError> {
            self.events.push(event);
            Ok(())
        }
    }

    fn request() -> LlmRequest {
        LlmRequest::new("deepseek-chat", vec![Message::user("привет")])
    }

    #[tokio::test]
    async fn delivers_steps_and_returns_usage() {
        let usage = LlmUsage::new(3, 5, 8);
        let provider = MockProvider::new(vec![vec![
            LlmEvent::TextDelta("при".to_owned()),
            LlmEvent::TextDelta("вет".to_owned()),
            LlmEvent::Done {
                reason: FinishReason::Stop,
                usage,
            },
        ]]);
        let mut sink = CollectSink::default();

        let reported = provider.stream(request(), &mut sink).await.expect("шаг");

        assert_eq!(reported, usage);
        assert_eq!(sink.events.len(), 3);
        assert_eq!(provider.remaining_steps(), 0);
        assert_eq!(provider.requests().len(), 1);
    }

    #[tokio::test]
    async fn exhausted_queue_is_an_error() {
        let provider = MockProvider::new(Vec::new());
        let mut sink = CollectSink::default();
        let error = provider
            .stream(request(), &mut sink)
            .await
            .expect_err("шагов нет");
        assert!(matches!(error, CoreError::Provider(_)));
    }

    #[tokio::test]
    async fn sink_error_aborts_stream() {
        struct FailingSink;
        impl LlmSink for FailingSink {
            fn on_event(&mut self, _event: LlmEvent) -> Result<(), CoreError> {
                Err(CoreError::Cancelled)
            }
        }

        let provider = MockProvider::new(vec![vec![
            LlmEvent::TextDelta("x".to_owned()),
            LlmEvent::Done {
                reason: FinishReason::Stop,
                usage: LlmUsage::default(),
            },
        ]]);
        let error = provider
            .stream(request(), &mut FailingSink)
            .await
            .expect_err("приёмник отменил поток");
        assert!(matches!(error, CoreError::Cancelled));
    }

    #[test]
    fn usage_from_seq_event_is_returned_when_done_missing() {
        // Проверяем маппинг через публичное поведение: шаг с Usage без Done.
        let provider = MockProvider::new(vec![vec![LlmEvent::Usage(LlmUsage::new(1, 2, 3))]]);
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("runtime");
        let mut sink = CollectSink::default();
        let usage = runtime
            .block_on(provider.stream(request(), &mut sink))
            .expect("шаг");
        assert_eq!(usage, LlmUsage::new(1, 2, 3));
        let _ = Message::new(Role::User);
    }
}
