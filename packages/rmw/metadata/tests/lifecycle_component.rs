//! GitHub #5878 -- a Rust `LifecycleComponent`: its node gets its own REP-2002
//! machine when it registers, the machine runs the component's callbacks with
//! the component's state, a `Failure` keeps the node where it was, and the
//! metadata probe states the node code-managed.
//!
//! On the `metadata` backend, so the machine is real and nothing goes on a
//! wire; the same machine serves the five services on a transport.

// The posix C port defines the `nros_platform_*` symbols; naming the crate
// links it.
extern crate nros_platform_cffi as _;

use std::sync::Mutex;

use nros::{
    Callback, CallbackCtx, Component, ExecutableNode, LifecycleComponent, LifecycleHooks,
    LifecycleState, MetadataRecorder, NodeContext, NodeOptions, NodeResult, TransitionCtx,
    TransitionResult, lifecycle::LifecycleTransition,
};

/// One test drives the metadata backend at a time.
static LOCK: Mutex<()> = Mutex::new(());

fn lock() -> std::sync::MutexGuard<'static, ()> {
    LOCK.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn metadata_executor() -> nros::Executor<'static> {
    let _ = nros_rmw_metadata::nros_rmw_metadata_register();
    let config = nros::ExecutorConfig::new("").rmw("metadata");
    nros::Executor::open(&config).expect("the metadata backend must open")
}

/// What the callbacks saw, in order: `(hook, previous, ctx.current_state())`.
static SEEN: Mutex<Vec<(&'static str, LifecycleState, LifecycleState)>> = Mutex::new(Vec::new());

struct Managed;

/// The component's state: whether `on_configure` refuses, and how many
/// configures it served.
#[derive(Default)]
struct State {
    refuse_configure: bool,
    configures: u32,
}

impl Component for Managed {
    const NAME: &'static str = "managed";
    const ENTITY_BOUNDS: nros::EntityBounds = nros::EntityBounds::exact(0, 0, 0, 0, 0);

    fn register(ctx: &mut NodeContext<'_>) -> NodeResult<()> {
        let _node = ctx.create_node(NodeOptions::new("managed"))?;
        Ok(())
    }
}

impl ExecutableNode for Managed {
    type State = State;
    const HAS_TICK: bool = false;
    const LIFECYCLE: Option<LifecycleHooks<State>> = nros::lifecycle_hooks!(Self);

    fn init() -> State {
        State {
            refuse_configure: true,
            configures: 0,
        }
    }

    fn on_callback(_state: &mut State, _callback: Callback<'_>, _ctx: &mut CallbackCtx<'_>) {}
}

impl LifecycleComponent for Managed {
    fn on_configure(
        state: &mut State,
        previous: LifecycleState,
        ctx: &mut TransitionCtx<'_, '_>,
    ) -> TransitionResult {
        SEEN.lock()
            .unwrap()
            .push(("configure", previous, ctx.current_state()));
        if core::mem::take(&mut state.refuse_configure) {
            return TransitionResult::Failure;
        }
        state.configures += 1;
        TransitionResult::Success
    }

    fn on_activate(
        state: &mut State,
        previous: LifecycleState,
        ctx: &mut TransitionCtx<'_, '_>,
    ) -> TransitionResult {
        SEEN.lock()
            .unwrap()
            .push(("activate", previous, ctx.current_state()));
        assert_eq!(state.configures, 1, "the state is the component's own");
        TransitionResult::Success
    }
}

/// A plain component, for the probe's negative.
struct Plain;

impl Component for Plain {
    const NAME: &'static str = "plain";
    const ENTITY_BOUNDS: nros::EntityBounds = nros::EntityBounds::exact(0, 0, 0, 0, 0);

    fn register(ctx: &mut NodeContext<'_>) -> NodeResult<()> {
        let _node = ctx.create_node(NodeOptions::new("plain"))?;
        Ok(())
    }
}

nros::declarative_component!(Plain);

fn drive(
    runtime: &mut nros::__macro::ExecutorNodeRuntime,
    node: nros_node::executor::NodeId,
    transition: LifecycleTransition,
) -> LifecycleState {
    let exec = unsafe {
        // SAFETY: `runtime` is a live, exclusively borrowed runtime.
        nros::__macro::ExecutorNodeRuntime::executor_ptr(runtime)
    };
    // SAFETY: `exec` is the runtime's live executor; this thread is the only
    // one driving it, and no reference into it is held across the call, which
    // runs the component's callbacks with none live either.
    let ran =
        unsafe { nros_node::Executor::lifecycle_change_state_raw(exec, Some(node), transition) };
    assert!(ran.is_some(), "the managed node holds a machine");
    runtime
        .executor_mut()
        .lifecycle_state_machine_on(node)
        .expect("the managed node holds a machine")
        .state()
}

#[test]
fn a_lifecycle_component_runs_its_callbacks_and_a_failure_keeps_its_state() {
    let _guard = lock();
    SEEN.lock().unwrap().clear();
    let mut runtime = nros::__macro::ExecutorNodeRuntime::from_executor(metadata_executor());
    runtime
        .register_node::<Managed>()
        .expect("a managed component registers");
    let node = runtime
        .executor_mut()
        .managed_node_id("managed", "/")
        .expect("the component created its node");
    assert_eq!(
        runtime
            .executor_mut()
            .lifecycle_machine_nodes()
            .collect::<Vec<_>>(),
        vec![Some(node)],
        "the component's node, and only it, holds a machine"
    );

    // The first configure is refused: the node stays unconfigured.
    assert_eq!(
        drive(&mut runtime, node, LifecycleTransition::Configure),
        LifecycleState::Unconfigured
    );
    // The second succeeds, and activation follows.
    assert_eq!(
        drive(&mut runtime, node, LifecycleTransition::Configure),
        LifecycleState::Inactive
    );
    assert_eq!(
        drive(&mut runtime, node, LifecycleTransition::Activate),
        LifecycleState::Active
    );
    // Deactivate has no override: the default succeeds.
    assert_eq!(
        drive(&mut runtime, node, LifecycleTransition::Deactivate),
        LifecycleState::Inactive
    );

    assert_eq!(
        *SEEN.lock().unwrap(),
        vec![
            (
                "configure",
                LifecycleState::Unconfigured,
                LifecycleState::Unconfigured
            ),
            (
                "configure",
                LifecycleState::Unconfigured,
                LifecycleState::Unconfigured
            ),
            (
                "activate",
                LifecycleState::Inactive,
                LifecycleState::Inactive
            ),
        ],
        "each callback sees the state its transition starts from"
    );
}

#[test]
fn a_plain_component_gets_no_machine() {
    let _guard = lock();
    let mut runtime = nros::__macro::ExecutorNodeRuntime::from_executor(metadata_executor());
    runtime.register_node::<Plain>().expect("registers");
    assert_eq!(runtime.executor_mut().lifecycle_machine_nodes().count(), 0);
}

fn probe_json<C: Component>(managed: bool) -> String {
    let mut executor = metadata_executor();
    let mut recorder = MetadataRecorder::default();
    nros::__macro::record_node_metadata_seeded_watching_prose::<C>(
        &mut recorder,
        &mut executor,
        &[],
    )
    .expect("registers");
    nros::__macro::record_component_lifecycle(&mut recorder, managed);
    recorder
        .to_source_metadata_json(&nros::SourceMetadataExport::new("p", C::NAME))
        .expect("serializes")
}

/// The probe harness's two lines, as the CLI generates them: the managed
/// component's node is stated `lifecycle`, the plain one's is not.
#[test]
fn the_probe_states_exactly_the_managed_component_code_managed() {
    let _guard = lock();
    let managed = probe_json::<Managed>(nros::__lifecycle_managed!(Managed));
    assert!(managed.contains("\"lifecycle\":true"), "{managed}");
    let plain = probe_json::<Plain>(nros::__lifecycle_managed!(Plain));
    assert!(!plain.contains("\"lifecycle\""), "{plain}");
}
