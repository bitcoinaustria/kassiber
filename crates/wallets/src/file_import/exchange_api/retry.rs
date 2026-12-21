//! A provider can throttle a successful HTTP request in its JSON answer.
//! Keep the retry inside one page, outside the signature and any nonce lock.
//! HTTP failures have their own bounded retry in kassiber-chain.
use super::*;

const RATE_LIMIT: [u64; 4] = [10, 20, 40, 60];
const UNAVAILABLE: [u64; 2] = [1, 2];

#[cfg(test)]
thread_local! {
    pub(super) static WAITS: std::cell::RefCell<Vec<Duration>> = const { std::cell::RefCell::new(vec![]) };
}

impl Client<'_> {
    /// Fetch errors (including exhausted HTTP retries) leave at once. Only
    /// an explicit transient condition in the decoded answer repeats a page.
    pub(super) fn page<R, T>(
        &self,
        mut fetch: impl FnMut() -> Result<R, AppError>,
        decode: impl Fn(R) -> Result<T, AppError>,
    ) -> Result<T, AppError> {
        let mut attempt = 0;
        loop {
            let error = match decode(fetch()?) {
                Err(error) if error.retryable => error,
                result => return result,
            };
            let delays: &[u64] = match error.code.as_str() {
                "rate_limited" => &RATE_LIMIT,
                "upstream_error" => &UNAVAILABLE,
                _ => return Err(error),
            };
            let Some(&default) = delays.get(attempt) else {
                return Err(error);
            };
            let seconds = error
                .details
                .as_ref()
                .and_then(|d| get(d, "retry_after_seconds"))
                .and_then(|v| match v {
                    Py::Int(n) => u64::try_from(n.clone()).ok(),
                    _ => None,
                })
                .unwrap_or(default);
            self.wait(Duration::from_secs(seconds.max(1)), error)?;
            attempt += 1;
        }
    }

    /// Both pacing and retries spend the action's original budget. A remote
    /// timestamp must never overflow Instant, extend the budget or keep a
    /// revoked action waiting for minutes.
    pub(super) fn wait(&self, delay: Duration, exhausted: AppError) -> Result<(), AppError> {
        self.authorize()?;
        let remaining = self.deadline.saturating_duration_since(Instant::now());
        if delay >= remaining {
            return Err(exhausted);
        }
        self.http.exchange_pause(delay);
        #[cfg(test)]
        WAITS.with_borrow_mut(|waits| waits.push(delay));
        #[cfg(not(test))]
        {
            let wake = Instant::now() + delay;
            while let Some(left) = wake.checked_duration_since(Instant::now()) {
                std::thread::sleep(left.min(Duration::from_millis(100)));
                self.authorize()?;
            }
        }
        Ok(())
    }

    pub(super) fn limited(&self) -> AppError {
        AppError::new(
            "rate_limited",
            format!("{} rate limited the request", self.source),
        )
        .retryable(true)
        .with_hint("Wait a minute, then try again.")
    }

    pub(super) fn unavailable(&self) -> AppError {
        AppError::new(
            "upstream_error",
            format!("{} is temporarily unavailable", self.source),
        )
        .retryable(true)
        .with_hint("Wait for the service to recover, then try again.")
    }
}
