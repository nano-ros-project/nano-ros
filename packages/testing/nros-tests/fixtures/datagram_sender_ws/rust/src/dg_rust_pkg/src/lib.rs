//! Every 100 ms it sends `nros-datagram-rust-<n>` through the `panel` sender
//! its system.toml declares.

#![no_std]

use core::fmt::Write as _;
use nros::{
    Callback, CallbackCtx, Component, DeclarativeNode, ExecutableNode, NodeContext, NodeOptions,
    NodeResult, TimerDuration,
};

pub struct Sender;

impl Component for Sender {
    const NAME: &'static str = "dg_rust";
    const ENTITY_BOUNDS: nros::EntityBounds = nros::EntityBounds::exact(0, 0, 0, 0, 0);

    fn register(ctx: &mut NodeContext<'_>) -> NodeResult<()> {
        let mut node = ctx.create_node(NodeOptions::new("dg_rust"))?;
        let _timer =
            node.create_timer_for_callback_name("on_send", TimerDuration::from_millis(100))?;
        Ok(())
    }
}

/// A payload buffer `write!` can fill.
struct Payload {
    buf: [u8; 64],
    len: usize,
}

impl core::fmt::Write for Payload {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        let end = self.len + s.len();
        let dst = self.buf.get_mut(self.len..end).ok_or(core::fmt::Error)?;
        dst.copy_from_slice(s.as_bytes());
        self.len = end;
        Ok(())
    }
}

impl ExecutableNode for Sender {
    /// Datagrams sent.
    type State = u32;
    const HAS_TICK: bool = false;

    fn init() -> Self::State {
        0
    }

    fn on_callback(state: &mut Self::State, callback: Callback<'_>, ctx: &mut CallbackCtx<'_>) {
        if callback.as_str() != "on_send" {
            return;
        }
        let Some(tx) = ctx.datagram_sender("panel") else {
            return;
        };
        let mut payload = Payload {
            buf: [0; 64],
            len: 0,
        };
        if write!(payload, "nros-datagram-rust-{}", *state).is_ok()
            && tx.send(&payload.buf[..payload.len]).is_ok()
        {
            *state = state.wrapping_add(1);
        }
    }
}

nros::node!(Sender);
