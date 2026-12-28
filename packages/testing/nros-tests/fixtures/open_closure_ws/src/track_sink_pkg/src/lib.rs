//! A component that subscribes to `track_msgs/TrackList`, a bounded message
//! past the 1024 B crate-default receive buffer, in an image whose message
//! closure also holds `std_msgs`' unbounded types. The subscription's
//! build-time receive-buffer check passes only if the buffer is derived from
//! the bounded type, with no knob stated. It also subscribes to
//! `std_msgs/String`, an unbounded type, so the build warns that a sample of
//! it past the take buffer is dropped (the warning path, not only the note).

#![no_std]

use nros::{
    Callback, CallbackCtx, Component, DeclarativeNode, ExecutableNode, NodeContext, NodeOptions,
    NodeResult,
};
use std_msgs::msg::String as StringMsg;
use track_msgs::msg::TrackList;

pub struct TrackSink;

impl Component for TrackSink {
    const NAME: &'static str = "track_sink";
    const ENTITY_BOUNDS: nros::EntityBounds = nros::EntityBounds::exact(0, 0, 0, 0, 0);

    fn register(ctx: &mut NodeContext<'_>) -> NodeResult<()> {
        let mut node = ctx.create_node(NodeOptions::new("track_sink"))?;
        let _sub = node.create_subscription_for_callback_name::<TrackList>("on_tracks", "/tracks")?;
        let _text = node.create_subscription_for_callback_name::<StringMsg>("on_text", "/text")?;
        Ok(())
    }
}

impl ExecutableNode for TrackSink {
    /// Samples seen.
    type State = u32;
    const HAS_TICK: bool = false;

    fn init() -> Self::State {
        0
    }

    fn on_callback(state: &mut Self::State, callback: Callback<'_>, ctx: &mut CallbackCtx<'_>) {
        let seen = match callback.as_str() {
            "on_tracks" => ctx.message::<TrackList>().is_ok(),
            "on_text" => ctx.message::<StringMsg>().is_ok(),
            _ => false,
        };
        if seen {
            *state = state.wrapping_add(1);
        }
    }
}

nros::node!(TrackSink);
