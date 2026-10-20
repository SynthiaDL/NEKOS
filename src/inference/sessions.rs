//! Generic physical conversation locks and backend-configured rotation.
/// Serialize calls sharing one persisted provider conversation.
#[derive(Default)]
pub(crate) struct LaneLocks(tokio::sync::Mutex<LaneMap>);
type LaneMap = std::collections::HashMap<(String, String), std::sync::Arc<tokio::sync::Mutex<()>>>;

impl LaneLocks {
    pub(crate) async fn get(
        &self,
        session: &str,
        lane: &str,
    ) -> std::sync::Arc<tokio::sync::Mutex<()>> {
        let mut locks = self.0.lock().await;
        std::sync::Arc::clone(
            locks
                .entry((session.into(), lane.into()))
                .or_insert_with(|| std::sync::Arc::new(tokio::sync::Mutex::new(()))),
        )
    }
}

/// Durable consumers may record a session before any user input is sent.
/// The transport knows neither gameplay attempts nor canonical story state.
pub(crate) trait ConversationHooks: Send + Sync {
    fn initialized(
        &self,
        id: &str,
    ) -> impl std::future::Future<Output = crate::inference::Result<()>> + Send;
    fn failed(&self) -> impl std::future::Future<Output = crate::inference::Result<()>> + Send;
}

impl ConversationHooks for () {
    fn initialized(
        &self,
        _: &str,
    ) -> impl std::future::Future<Output = crate::inference::Result<()>> + Send {
        std::future::ready(Ok(()))
    }
    fn failed(&self) -> impl std::future::Future<Output = crate::inference::Result<()>> + Send {
        std::future::ready(Ok(()))
    }
}

/// Backend-configured economic period. No provider prices are inferred here.
#[allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss
)]
pub(crate) fn economic_period_for(clean: u64, growth: u64, read_ratio: f64) -> Option<u64> {
    if clean == 0 || growth == 0 {
        return None;
    }
    let a = (1.0 - read_ratio) * clean.saturating_sub(growth) as f64;
    let b = read_ratio * growth as f64 / 2.0;
    let low = ((a / b).sqrt().floor() as u64).max(2);
    let high = low + 1;
    let cost = |n: u64| a / n as f64 + b * (n - 1) as f64;
    Some(if cost(high) < cost(low) { high } else { low })
}

#[cfg(test)]
mod tests {
    use super::economic_period_for;
    #[test]
    fn economic_rotation_uses_the_configured_backend_price() {
        assert_eq!(economic_period_for(40000, 6000, 0.1), Some(10));
        assert!(economic_period_for(40000, 6000, 0.5).unwrap() < 10);
        assert_eq!(economic_period_for(0, 6000, 0.1), None);
        assert_eq!(economic_period_for(40000, 0, 0.1), None);
    }
}
