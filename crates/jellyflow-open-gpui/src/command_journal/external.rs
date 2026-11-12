use jellyflow_runtime::{
    graph::GraphVersion,
    interaction::{ExternalGraphCompletion, ExternalGraphRequest, ExternalGraphRequestIdentity},
};

use super::*;

#[cfg(test)]
mod tests;

pub(super) enum CommandPayload {
    Runtime(GraphCommand),
    External {
        request: Option<Box<ExternalGraphRequest>>,
        identity: ExternalGraphRequestIdentity,
        expected_version: GraphVersion,
        result: Option<Rc<ExternalCompletion>>,
    },
}

impl CommandPayload {
    pub(super) fn external(request: ExternalGraphRequest) -> Self {
        Self::External {
            identity: request.identity().clone(),
            expected_version: request.expected_version(),
            request: Some(Box::new(request)),
            result: None,
        }
    }

    pub(super) fn is_external(&self) -> bool {
        matches!(self, Self::External { .. })
    }

    pub(super) fn runtime_command(&self) -> Option<&GraphCommand> {
        match self {
            Self::Runtime(command) => Some(command),
            Self::External { .. } => None,
        }
    }

    pub(super) fn classify_result(
        &self,
        result: OpenGpuiCommandTicketResult,
    ) -> DetachedCommandResult {
        match self {
            Self::Runtime(_) => DetachedCommandResult::Runtime(result),
            Self::External {
                request,
                result: receiver,
                ..
            } => {
                if let Some(result) = receiver.as_ref().and_then(|receiver| receiver.take_ready()) {
                    return DetachedCommandResult::External(result);
                }
                let error = match result {
                    Ok(_) => OpenGpuiCommandTicketError::FeedbackOutcomeUnknown,
                    Err(OpenGpuiCommandTicketFailure::DefinitelyNotExecuted(error))
                    | Err(OpenGpuiCommandTicketFailure::ExecutionUnknown(error)) => error,
                };
                let failure = if request.is_some() {
                    OpenGpuiCommandTicketFailure::definitely_not_executed(error)
                } else {
                    OpenGpuiCommandTicketFailure::execution_unknown(error)
                };
                DetachedCommandResult::External(Err(failure))
            }
        }
    }
}

pub(super) enum DetachedCommandResult {
    Runtime(OpenGpuiCommandTicketResult),
    External(Result<ExternalGraphCompletion, OpenGpuiCommandTicketFailure>),
}

pub(super) type ExternalCompletion =
    OneShotCompletion<Result<ExternalGraphCompletion, OpenGpuiCommandTicketFailure>>;

/// Why an original native request could not accept the supplied domain completion.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum OpenGpuiExternalGraphCompletionError {
    #[error("the completion belongs to another external graph request")]
    RequestMismatch,
    #[error("the original external graph journal is temporarily borrowed")]
    Busy,
    #[error("the original native request has been retired")]
    Retired,
}

/// A failed completion retains its original port and evidence for repair or explicit disposal.
#[derive(Debug, thiserror::Error)]
#[error("{error}")]
pub struct OpenGpuiExternalGraphCompletionFailure {
    retained: Box<(OpenGpuiExternalGraphCompletionPort, ExternalGraphCompletion)>,
    error: OpenGpuiExternalGraphCompletionError,
}

impl OpenGpuiExternalGraphCompletionFailure {
    #[must_use]
    pub fn error(&self) -> OpenGpuiExternalGraphCompletionError {
        self.error
    }

    pub fn into_parts(
        self,
    ) -> (
        OpenGpuiExternalGraphCompletionPort,
        ExternalGraphCompletion,
        OpenGpuiExternalGraphCompletionError,
    ) {
        let (port, completion) = *self.retained;
        (port, completion, self.error)
    }
}

/// One-shot, UI-thread completion capability for the exact delivered native request.
///
/// The port owns no Window, native resources or domain writer. Call it after the original domain
/// operation and publication have produced their matching completion. Dropping a delivered port
/// reports an unknown execution outcome; it never authorizes replay.
#[must_use = "retain the completion port until its original domain result is known"]
pub struct OpenGpuiExternalGraphCompletionPort {
    journal: Weak<OpenGpuiCommandJournal>,
    batch_id: u64,
    identity: ExternalGraphRequestIdentity,
    expected_version: GraphVersion,
    completion: Option<Rc<ExternalCompletion>>,
}

impl std::fmt::Debug for OpenGpuiExternalGraphCompletionPort {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("OpenGpuiExternalGraphCompletionPort")
            .field("identity", &self.identity)
            .field("expected_version", &self.expected_version)
            .finish_non_exhaustive()
    }
}

impl OpenGpuiExternalGraphCompletionPort {
    pub fn complete(
        mut self,
        completion: ExternalGraphCompletion,
    ) -> Result<(), OpenGpuiExternalGraphCompletionFailure> {
        let validation = if completion.identity() != &self.identity
            || completion.expected_version() != self.expected_version
        {
            Err(OpenGpuiExternalGraphCompletionError::RequestMismatch)
        } else {
            self.journal
                .upgrade()
                .ok_or(OpenGpuiExternalGraphCompletionError::Retired)
                .and_then(|journal| journal.validate_external_port(self.batch_id))
        };
        if let Err(error) = validation {
            return Err(OpenGpuiExternalGraphCompletionFailure {
                retained: Box::new((self, completion)),
                error,
            });
        }
        if let Some(receiver) = self.completion.take() {
            receiver.resolve(Ok(completion));
        }
        Ok(())
    }
}

impl Drop for OpenGpuiExternalGraphCompletionPort {
    fn drop(&mut self) {
        if let Some(receiver) = self.completion.take() {
            let mut panics = OpenGpuiPanicAccumulator::default();
            panics.capture(|| {
                receiver.resolve(Err(OpenGpuiCommandTicketFailure::execution_unknown(
                    OpenGpuiCommandTicketError::ExternalResultDropped,
                )));
            });
            let _ = panics.suppress();
        }
    }
}

pub(crate) struct OpenGpuiExternalGraphResult {
    completion: Rc<ExternalCompletion>,
}

impl Future for OpenGpuiExternalGraphResult {
    type Output = Result<ExternalGraphCompletion, OpenGpuiCommandTicketFailure>;

    fn poll(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Self::Output> {
        self.completion.poll(context)
    }
}

pub(crate) struct OpenGpuiExternalDelivery {
    pub(crate) request: ExternalGraphRequest,
    pub(crate) completion: OpenGpuiExternalGraphCompletionPort,
    pub(crate) result: OpenGpuiExternalGraphResult,
    pub(crate) batch_id: u64,
}

impl OpenGpuiCommandJournal {
    fn validate_external_port(
        &self,
        batch_id: u64,
    ) -> Result<(), OpenGpuiExternalGraphCompletionError> {
        let state = self
            .state
            .try_borrow()
            .map_err(|_| OpenGpuiExternalGraphCompletionError::Busy)?;
        if state.status == JournalStatus::Closing {
            return Err(OpenGpuiExternalGraphCompletionError::Busy);
        }
        if state.status != JournalStatus::Open
            || !state.in_flight.as_ref().is_some_and(|batch| {
                batch.id == batch_id && batch.phase == InFlightPhase::ExternalDelivered
            })
        {
            return Err(OpenGpuiExternalGraphCompletionError::Retired);
        }
        Ok(())
    }

    pub(crate) fn take_external_delivery(
        self: &Rc<Self>,
    ) -> Result<Option<OpenGpuiExternalDelivery>, OpenGpuiCommandBatchStateError> {
        self.drain_deferred_abandonments();
        let mut state = self
            .state
            .try_borrow_mut()
            .map_err(|_| OpenGpuiCommandBatchStateError::Busy)?;
        if state.status != JournalStatus::Open {
            return Ok(None);
        }
        let Some(batch) = state
            .in_flight
            .as_mut()
            .filter(|batch| batch.phase == InFlightPhase::ExternalReady)
        else {
            return Ok(None);
        };
        let Some(JournalEntry {
            command:
                CommandPayload::External {
                    request,
                    identity,
                    expected_version,
                    result,
                },
            ..
        }) = batch.entries.first_mut()
        else {
            return Err(OpenGpuiCommandBatchStateError::UnknownBatch);
        };
        let request = request
            .take()
            .ok_or(OpenGpuiCommandBatchStateError::UnknownBatch)?;
        let completion = Rc::new(ExternalCompletion::new());
        *result = Some(Rc::clone(&completion));
        batch.phase = InFlightPhase::ExternalDelivered;
        Ok(Some(OpenGpuiExternalDelivery {
            request: *request,
            completion: OpenGpuiExternalGraphCompletionPort {
                journal: Rc::downgrade(self),
                batch_id: batch.id,
                identity: identity.clone(),
                expected_version: *expected_version,
                completion: Some(Rc::clone(&completion)),
            },
            result: OpenGpuiExternalGraphResult { completion },
            batch_id: batch.id,
        }))
    }

    pub(crate) fn complete_external(
        &self,
        batch_id: u64,
        result: Result<ExternalGraphCompletion, OpenGpuiCommandTicketFailure>,
    ) -> Result<Vec<OpenGpuiCompletedCommand>, OpenGpuiCommandBatchStateError> {
        if let Ok(completion) = &result {
            let state = self
                .state
                .try_borrow()
                .map_err(|_| OpenGpuiCommandBatchStateError::Busy)?;
            let matches = state.in_flight.as_ref().is_some_and(|batch| {
                batch.id == batch_id
                    && batch
                        .entries
                        .first()
                        .is_some_and(|entry| match &entry.command {
                            CommandPayload::External {
                                identity,
                                expected_version,
                                ..
                            } => {
                                completion.identity() == identity
                                    && completion.expected_version() == *expected_version
                            }
                            CommandPayload::Runtime(_) => false,
                        })
            });
            if !matches {
                return Err(OpenGpuiCommandBatchStateError::UnknownBatch);
            }
        }
        let (entries, barriers) =
            self.take_batch(batch_id, Some(InFlightPhase::ExternalDelivered))?;
        let Some(entry) = entries.into_iter().next() else {
            return Err(OpenGpuiCommandBatchStateError::UnknownBatch);
        };
        let completed = vec![OpenGpuiCompletedCommand {
            origin: entry.origin,
            result: Some(DetachedCommandResult::External(result)),
            completion: entry.completion,
            retired_request: None,
        }];
        Ok(self.publish_completed_commands(completed, barriers, Ok(())))
    }
}

impl OpenGpuiCompletedCommand {
    pub(crate) fn is_external(&self) -> bool {
        matches!(self.result, Some(DetachedCommandResult::External(_)))
    }

    pub(crate) fn into_external_result(
        mut self,
    ) -> Result<
        Result<ExternalGraphCompletion, OpenGpuiCommandTicketFailure>,
        Box<OpenGpuiCompletedCommand>,
    > {
        match self.result.take() {
            Some(DetachedCommandResult::External(result)) if self.completion.is_none() => {
                Ok(result)
            }
            result => {
                self.result = result;
                Err(Box::new(self))
            }
        }
    }
}
