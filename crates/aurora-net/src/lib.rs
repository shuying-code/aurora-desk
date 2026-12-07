//! Dual-stack transport helpers shared by the desktop client and the host.
//!
//! Instead of letting the OS resolver pick one address family (and silently
//! falling back to the other), `connect_evaluated` races IPv6 against IPv4
//! and measures an application-level WebSocket ping round-trip on each family
//! that connects. The smoother family wins; close measurements prefer IPv6
//! or stick with the previously used family to avoid flapping.

mod dual;
pub mod latest;

pub use dual::{
    connect_evaluated, connect_with_preference, relay_preferences, IpFamily, RelayChoice,
    RelayEndpoint, StickyPreferences,
};
