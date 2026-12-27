//! GitHub #7728 fixture -- the beat: a 10 ms timer whose callback counts into
//! `nros_fixture_beats`, an exported counter the host firmware reads before
//! and after a window, so the test sees the image's own thread ran between
//! `nros_app_start` and `nros_app_stop` and stopped after it.

#![no_std]

use core::sync::atomic::{AtomicU32, Ordering};
use nros::{
    Callback, CallbackCtx, Component, DeclarativeNode, ExecutableNode, NodeContext, NodeOptions,
    NodeResult, TimerDuration,
};

/// Timer callbacks run so far. Read by the host (`host/main.c`).
#[unsafe(no_mangle)]
pub static nros_fixture_beats: AtomicU32 = AtomicU32::new(0);

pub struct Beat;

impl Component for Beat {
    const NAME: &'static str = "beat";
    const ENTITY_BOUNDS: nros::EntityBounds = nros::EntityBounds::exact(0, 0, 0, 0, 0);

    fn register(ctx: &mut NodeContext<'_>) -> NodeResult<()> {
        let mut node = ctx.create_node(NodeOptions::new("beat"))?;
        let _timer =
            node.create_timer_for_callback_name("on_beat", TimerDuration::from_millis(10))?;
        Ok(())
    }
}

impl ExecutableNode for Beat {
    type State = ();
    const HAS_TICK: bool = false;

    fn init() -> Self::State {}

    fn on_callback(_state: &mut Self::State, callback: Callback<'_>, _ctx: &mut CallbackCtx<'_>) {
        if callback.as_str() == "on_beat" {
            nros_fixture_beats.fetch_add(1, Ordering::Relaxed);
        }
    }
}

nros::node!(Beat);
