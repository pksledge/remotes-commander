// Stand-in for the file flutter_rust_bridge's code generator writes for the Flutter UI.
// Remotes! Commander has no Dart side: nothing calls into Rust through this bridge. All
// that is left of it is what the rest of the crate needs to compile – the events for
// the Flutter UI must be something that could be sent to Dart.

use crate::flutter_ffi::EventToUI;
use flutter_rust_bridge::rust2dart::IntoIntoDart;
use flutter_rust_bridge::support::{DartAbi, IntoDart, IntoDartExceptPrimitive};

impl IntoDart for EventToUI {
    fn into_dart(self) -> DartAbi {
        ().into_dart()
    }
}

impl IntoDartExceptPrimitive for EventToUI {}

impl IntoIntoDart<EventToUI> for EventToUI {
    fn into_into_dart(self) -> Self {
        self
    }
}
