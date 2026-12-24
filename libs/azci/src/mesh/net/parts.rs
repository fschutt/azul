//! The parts of the listener that run beside the one that takes the connections: the list of members, the requests to join, the sign of life. tokio ends
//! a task that panics and tells nobody, and a listener that does half of its work would go on for days. So a panic in a part ends the listener, which
//! is started again. A panic in the work for one connection ends that connection alone.

use std::future::Future;

use tokio::task::{JoinHandle, JoinSet};

/// The parts; they end with this value.
#[derive(Default)]
pub struct Parts(JoinSet<Option<&'static str>>);

/// A task that ends with the value.
struct Ending(JoinHandle<()>);

impl Drop for Ending {
    fn drop(&mut self) {
        self.0.abort();
    }
}

impl Parts {
    /// Starts the part for `name`: "the list of members".
    pub fn start(&mut self, name: &'static str, work: impl Future<Output = ()> + Send + 'static) {
        let mut part = Ending(tokio::spawn(work));
        self.0.spawn(async move { (&mut part.0).await.is_err_and(|end| end.is_panic()).then_some(name) });
    }

    /// Waits until a part panics, and says which.
    pub async fn fault(&mut self) -> String {
        while let Some(ended) = self.0.join_next().await {
            if let Ok(Some(name)) = ended {
                return format!("a fault of AzCI ended the part of the listener for {name}");
            }
        }
        std::future::pending().await
    }
}

#[cfg(test)]
#[path = "parts_test.rs"]
mod tests;
