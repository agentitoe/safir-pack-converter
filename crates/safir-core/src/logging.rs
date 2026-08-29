//! Tracing-based logging setup (spec section 28).
//!
//! Level control: `--verbose` on the CLI maps to `debug`, otherwise the
//! default is `info`. The `SAFIR_LOG` environment variable overrides
//! both, using standard `tracing_subscriber::EnvFilter` syntax.

use tracing_subscriber::EnvFilter;

/// Initialize process-wide logging. Safe to call multiple times; only the
/// first call has any effect (multiple application components may call it).
///
/// * `verbose` — `true` maps to the `debug` level, `false` to `info`.
pub fn init(verbose: bool) {
    let default = if verbose { "debug" } else { "info" };
    let filter = EnvFilter::try_from_env("SAFIR_LOG")
        .unwrap_or_else(|_| EnvFilter::new(format!("safir={default},safir_core={default}")));
    let _ = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_target(false)
        .try_init();
}

#[cfg(test)]
mod tests {
    #[test]
    fn init_is_idempotent() {
        super::init(false);
        super::init(true);
    }
}
