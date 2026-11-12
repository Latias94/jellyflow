use std::rc::Rc;

use futures_util::FutureExt;
use jellyflow_runtime::interaction::ExternalGraphRequest;
use open_gpui::Context;

use crate::command_journal::{
    OpenGpuiCommandTicketError, OpenGpuiCommandTicketFailure, OpenGpuiExternalDelivery,
    resolve_command_tickets,
};
use crate::panic_sink::OpenGpuiPanicAccumulator;

use super::{OpenGpuiExternalGraphCompletionPort, OpenGpuiSceneHost};

/// Application-owned transport for an external graph request and its exact completion port.
///
/// The callback owns neither a Window nor a native resource lease. It runs without a Host borrow
/// and may retain both arguments in the domain's existing command queue. Dropping the port or
/// panicking after delivery does not authorize replay of the request.
pub type OpenGpuiExternalGraphHandler =
    Rc<dyn Fn(ExternalGraphRequest, OpenGpuiExternalGraphCompletionPort) + 'static>;

impl OpenGpuiSceneHost {
    pub(super) fn schedule_external_graph_delivery(&mut self, cx: &mut Context<Self>) {
        if self.external_graph_task.is_some()
            || self.external_graph_handler.is_none()
            || self.close_reason().is_some()
        {
            return;
        }
        self.external_graph_task = Some(cx.spawn(async move |host, cx| {
            let delivery = host.update(cx, |host, cx| {
                if host.close_reason().is_some() {
                    host.external_graph_task.take();
                    return None;
                }
                match host.commands.take_external_delivery() {
                    Ok(Some(delivery)) => Some((host.external_graph_handler.clone(), delivery)),
                    Ok(None) => {
                        host.external_graph_task.take();
                        None
                    }
                    Err(error) => {
                        host.external_graph_task.take();
                        host.record_command_diagnostic(format!(
                            "failed to deliver native external graph request: {error}"
                        ));
                        cx.notify();
                        None
                    }
                }
            });
            let Ok(Some((handler, delivery))) = delivery else {
                return;
            };
            let OpenGpuiExternalDelivery {
                request,
                completion,
                result,
                batch_id,
            } = delivery;
            let mut panics = OpenGpuiPanicAccumulator::default();
            let (result, diagnostic) = match handler {
                Some(handler) => {
                    panics.capture(|| handler(request, completion));
                    if panics.is_empty() {
                        (result.await, None)
                    } else {
                        (
                            result.now_or_never().unwrap_or_else(|| {
                                Err(OpenGpuiCommandTicketFailure::execution_unknown(
                                    OpenGpuiCommandTicketError::ExternalResultDropped,
                                ))
                            }),
                            Some(
                                "native external graph handler panicked after delivery; the original request will not be replayed"
                                    .to_owned(),
                            ),
                        )
                    }
                }
                None => {
                    panics.capture(|| drop((request, completion, result)));
                    let message =
                        "native external graph request has no configured handler".to_owned();
                    (
                        Err(OpenGpuiCommandTicketFailure::definitely_not_executed(
                            OpenGpuiCommandTicketError::FramePreparation {
                                message: message.clone(),
                            },
                        )),
                        Some(message),
                    )
                }
            };
            let resolutions = host.update(cx, |host, cx| {
                host.external_graph_task.take();
                if host.terminal_reason.is_some() {
                    return Vec::new();
                }
                if let Some(message) = diagnostic {
                    host.record_command_diagnostic(message);
                }
                let completed = host.commands.complete_external(batch_id, result);
                let resolutions = host.settle_command_batch(completed);
                cx.notify();
                resolutions
            });
            if let Ok(resolutions) = resolutions {
                resolve_command_tickets(resolutions);
            }
            let _ = panics.suppress();
        }));
    }
}
