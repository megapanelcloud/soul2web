//! One call into a plugin may have to run a handler twice: the second time to report an upload
//! that will not be finished.

use soulshale_plugin::{Concurrent, Mode, Serialized};

/// The two ways a plugin is threaded; both can lend their state once more.
pub trait Again<P: 'static>: Mode<P> {
    /// The plugin's state for one more handler.
    fn again<'s>(this: &'s mut Self::This<'_>) -> Self::This<'s>;
}

impl<P: Send + 'static> Again<P> for Serialized {
    fn again<'s>(this: &'s mut &mut P) -> &'s mut P {
        this
    }
}

impl<P: Send + Sync + 'static> Again<P> for Concurrent {
    fn again<'s>(this: &'s mut &P) -> &'s P {
        this
    }
}
