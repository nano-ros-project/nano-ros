//! C++ FFI for rclcpp's `AsyncParametersClient` / `SyncParametersClient`.
//!
//! The client is nros-node's `ParameterClient`, placed in storage the C++
//! object owns (`NROS_PARAMETER_CLIENT_SIZE` bytes). Requests are sent per
//! service: names and prefixes as one packed buffer of NUL-terminated
//! strings, parameters one at a time through a callback. A reply is copied
//! out whole into a buffer the caller owns (`rclcpp::ParameterList` keeps
//! it), and read there later by the stateless `nros_cpp_param_reply_*`
//! functions, which check the bytes on every call. Nothing allocates.
//
// GitHub #7786 (RFC-0160 W4).

use core::ffi::{c_char, c_void};

use nros_node::{
    SerError,
    parameter_client::{
        DescribeParametersReply, GetParametersReply, ListParametersReply, ParameterClient,
        ParameterClientError, ParameterService, SetParametersReply, SetResultView, ValueKind,
        ValueRef, ValueView, parameter_type, parse_get_types_reply, parse_set_atomically_reply,
        write_parameter,
    },
};

use crate::{
    NROS_CPP_RET_ERROR, NROS_CPP_RET_EXCEEDS_BOUND, NROS_CPP_RET_INVALID_ARGUMENT,
    NROS_CPP_RET_NOT_FOUND, NROS_CPP_RET_OK, NROS_CPP_RET_TRANSPORT_ERROR, NROS_CPP_RET_TRY_AGAIN,
    cstr_to_str, nros_cpp_node_t, nros_cpp_ret_t,
};

// The C++ object holds the client in `alignas(8) uint8_t[NROS_PARAMETER_CLIENT_SIZE]`,
// sized by the probe of this very type.
const _: () = assert!(
    core::mem::size_of::<ParameterClient>() == nros::sizes::PARAMETER_CLIENT_SIZE,
    "ParameterClient diverges from nros::sizes::PARAMETER_CLIENT_SIZE"
);
const _: () = assert!(
    core::mem::align_of::<ParameterClient>() <= 8,
    "the C++ storage is 8-aligned"
);

/// `~/get_parameters`. The six codes are the order C++ names the services.
pub const NROS_CPP_PARAM_SERVICE_GET: u8 = 0;
/// `~/get_parameter_types`.
pub const NROS_CPP_PARAM_SERVICE_GET_TYPES: u8 = 1;
/// `~/set_parameters`.
pub const NROS_CPP_PARAM_SERVICE_SET: u8 = 2;
/// `~/set_parameters_atomically`.
pub const NROS_CPP_PARAM_SERVICE_SET_ATOMICALLY: u8 = 3;
/// `~/list_parameters`.
pub const NROS_CPP_PARAM_SERVICE_LIST: u8 = 4;
/// `~/describe_parameters`.
pub const NROS_CPP_PARAM_SERVICE_DESCRIBE: u8 = 5;

fn service(code: u8) -> Option<ParameterService> {
    ParameterService::ALL.get(usize::from(code)).copied()
}

/// One parameter to set, as C++ hands it over. The member the type selects
/// carries the value; the others are ignored. A bool, integer, double or
/// byte array is `array_len` elements behind its pointer.
///
/// A string array is `array_len` NUL-terminated strings, the first at
/// `string_array` and each next one `string_stride` bytes after the one
/// before: the layout of an array of fixed-capacity texts, which is what a
/// `rclcpp::Parameter` holds.
#[repr(C)]
pub struct nros_cpp_param_in_t {
    /// The parameter's name, null-terminated.
    pub name: *const c_char,
    /// `rcl_interfaces/msg/ParameterType` code.
    pub param_type: u8,
    /// The value for the bool code.
    pub bool_value: bool,
    /// The value for the integer code.
    pub integer_value: i64,
    /// The value for the double code.
    pub double_value: f64,
    /// The value for the string code, null-terminated.
    pub string_value: *const c_char,
    /// The elements for the byte-array code.
    pub byte_array: *const u8,
    /// The elements for the bool-array code.
    pub bool_array: *const bool,
    /// The elements for the integer-array code.
    pub integer_array: *const i64,
    /// The elements for the double-array code.
    pub double_array: *const f64,
    /// The first element for the string-array code, null-terminated.
    pub string_array: *const c_char,
    /// Bytes from one string-array element to the next.
    pub string_stride: usize,
    /// The element count behind the selected array pointer.
    pub array_len: usize,
}

/// Fill `*out` with parameter `index` of a set request; `false` refuses the
/// request. Called once per index, in order. What `*out` points at must stay
/// valid until the send returns.
pub type nros_cpp_param_in_cb_t =
    unsafe extern "C" fn(index: usize, out: *mut nros_cpp_param_in_t, ctx: *mut c_void) -> bool;

/// One value of a `get_parameters` reply, as C++ reads it. Valid for the
/// callback only.
///
/// Scalars are copied out. A string is `string_value` + `string_len` (not
/// null-terminated by contract). Byte and bool arrays are `byte_array` +
/// `array_len`, one byte per element. Integer, double and string arrays are
/// read element by element through `nros_cpp_param_item_*_at`, because the
/// reply's alignment is not the target's.
#[repr(C)]
pub struct nros_cpp_param_item_t {
    /// `rcl_interfaces/msg/ParameterType` code.
    pub param_type: u8,
    /// The value for the bool code.
    pub bool_value: bool,
    /// The value for the integer code.
    pub integer_value: i64,
    /// The value for the double code.
    pub double_value: f64,
    /// The value for the string code.
    pub string_value: *const c_char,
    /// Its length in bytes.
    pub string_len: usize,
    /// The elements of a byte or bool array.
    pub byte_array: *const u8,
    /// The element count of any array.
    pub array_len: usize,
    /// The value itself, for the element getters.
    pub view: *const c_void,
}

/// Called with one value of a `get_parameters` reply.
pub type nros_cpp_param_item_cb_t =
    unsafe extern "C" fn(index: usize, item: *const nros_cpp_param_item_t, ctx: *mut c_void);

fn client_ret(e: ParameterClientError) -> nros_cpp_ret_t {
    match e {
        ParameterClientError::RequestTooLarge | ParameterClientError::ReplyTooLarge { .. } => {
            NROS_CPP_RET_EXCEEDS_BOUND
        }
        ParameterClientError::Busy => NROS_CPP_RET_TRY_AGAIN,
        ParameterClientError::Transport(_) => NROS_CPP_RET_TRANSPORT_ERROR,
    }
}

/// # Safety
/// `storage` holds a live client.
unsafe fn client<'a>(storage: *mut c_void) -> Option<&'a mut ParameterClient> {
    // SAFETY: the caller's contract; null is refused.
    unsafe { (storage as *mut ParameterClient).as_mut() }
}

/// Create a client of `remote_node`'s six parameter services in `storage`
/// (`NROS_PARAMETER_CLIENT_SIZE` bytes, 8-aligned). `remote_node` is
/// absolute, relative to the node's namespace, or empty for the node itself.
///
/// # Safety
/// `node` is a live node; `remote_node` is null-terminated; `storage` is
/// writable for `NROS_PARAMETER_CLIENT_SIZE` bytes and holds no live client.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nros_cpp_parameter_client_create(
    node: *const nros_cpp_node_t,
    remote_node: *const c_char,
    storage: *mut c_void,
) -> nros_cpp_ret_t {
    if node.is_null() || storage.is_null() {
        return NROS_CPP_RET_INVALID_ARGUMENT;
    }
    // SAFETY: non-null, and live by the caller's contract.
    let node_ref = unsafe { &*node };
    if node_ref.executor.is_null() {
        return NROS_CPP_RET_INVALID_ARGUMENT;
    }
    // SAFETY: null-terminated by the caller's contract.
    let Some(remote) = (unsafe { cstr_to_str(remote_node) }) else {
        return NROS_CPP_RET_INVALID_ARGUMENT;
    };
    // A handle that carries no node is refused rather than guessed as the
    // primary node: the client would answer for another node's name.
    let Some(id) = crate::node_id_opt(node_ref) else {
        return NROS_CPP_RET_INVALID_ARGUMENT;
    };
    // SAFETY: the node's executor is live by the caller's contract.
    let mut ctx_ref = unsafe { crate::cpp_ctx_locked(node_ref.executor) };
    let ctx: &mut crate::CppContext = &mut ctx_ref;
    // SAFETY: `storage` is writable, aligned and sized for a client, and
    // holds none (the caller's contract); `MaybeUninit` has its layout.
    let slot = unsafe { &mut *(storage as *mut core::mem::MaybeUninit<ParameterClient>) };
    // In place: the client is large, and a C++ caller on a small task stack
    // must not hold a second copy of it while it is built.
    match ctx
        .executor
        .with_node_try(id, |h| h.create_parameter_client_in(remote, slot))
    {
        Ok(()) => NROS_CPP_RET_OK,
        Err(e) => crate::node_error_to_cpp_ret(e),
    }
}

/// Drop the client in `storage`. Its six service clients are released.
///
/// # Safety
/// `storage` holds a live client, which is not used again.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nros_cpp_parameter_client_destroy(storage: *mut c_void) -> nros_cpp_ret_t {
    if storage.is_null() {
        return NROS_CPP_RET_INVALID_ARGUMENT;
    }
    // SAFETY: a live client by the caller's contract, dropped once.
    unsafe { core::ptr::drop_in_place(storage as *mut ParameterClient) };
    NROS_CPP_RET_OK
}

/// Whether all six of the remote node's services are matched: `*ready`.
///
/// # Safety
/// `storage` holds a live client; `ready` is writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nros_cpp_parameter_client_services_ready(
    storage: *mut c_void,
    ready: *mut bool,
) -> nros_cpp_ret_t {
    // SAFETY: the caller's contract.
    let (Some(c), false) = ((unsafe { client(storage) }), ready.is_null()) else {
        return NROS_CPP_RET_INVALID_ARGUMENT;
    };
    match c.services_are_ready() {
        Ok(r) => {
            // SAFETY: non-null and writable by the caller's contract.
            unsafe { *ready = r };
            NROS_CPP_RET_OK
        }
        Err(e) => crate::node_error_to_cpp_ret(e),
    }
}

/// The most names one request carries: the store's parameter count bounds
/// what any one node can answer for.
const MAX_NAMES: usize = nros_params::MAX_PARAMETERS;

/// Split `len` bytes at `packed` into `n` NUL-terminated strings, into `out`.
/// `INVALID_ARGUMENT` for a null pointer, bad UTF-8, or a count or length
/// that disagrees; `EXCEEDS_BOUND` for more than `out` holds.
///
/// # Safety
/// `packed` is readable for `len` bytes and outlives `'a`.
unsafe fn unpack<'a, const N: usize>(
    packed: *const c_char,
    len: usize,
    n: usize,
    out: &mut heapless::Vec<&'a str, N>,
) -> nros_cpp_ret_t {
    if n == 0 {
        return NROS_CPP_RET_OK;
    }
    if packed.is_null() {
        return NROS_CPP_RET_INVALID_ARGUMENT;
    }
    if n > N {
        return NROS_CPP_RET_EXCEEDS_BOUND;
    }
    // SAFETY: readable for `len` bytes by the caller's contract.
    let bytes: &'a [u8] = unsafe { core::slice::from_raw_parts(packed.cast(), len) };
    let mut rest = bytes;
    for _ in 0..n {
        let Some(end) = rest.iter().position(|b| *b == 0) else {
            return NROS_CPP_RET_INVALID_ARGUMENT;
        };
        let Ok(s) = core::str::from_utf8(&rest[..end]) else {
            return NROS_CPP_RET_INVALID_ARGUMENT;
        };
        // `n <= N`, checked above.
        let _ = out.push(s);
        rest = &rest[end + 1..];
    }
    NROS_CPP_RET_OK
}

/// Send `get_parameters` (`service_code` = GET), `get_parameter_types`
/// (GET_TYPES) or `describe_parameters` (DESCRIBE) for the `n` names packed
/// NUL-terminated, one after another, in the `names_len` bytes at `names`.
/// `*seq` is the request's sequence id.
///
/// `NROS_CPP_RET_TRY_AGAIN` while that service's previous request waits;
/// `NROS_CPP_RET_EXCEEDS_BOUND` for more names than the store holds, or a
/// request that does not fit the reply buffer.
///
/// # Safety
/// `storage` holds a live client; `names` is readable for `names_len` bytes;
/// `seq` is null or writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nros_cpp_parameter_client_send_names(
    storage: *mut c_void,
    service_code: u8,
    names: *const c_char,
    names_len: usize,
    n: usize,
    seq: *mut i64,
) -> nros_cpp_ret_t {
    // SAFETY: the caller's contract.
    let Some(c) = (unsafe { client(storage) }) else {
        return NROS_CPP_RET_INVALID_ARGUMENT;
    };
    let mut v = heapless::Vec::<&str, MAX_NAMES>::new();
    // SAFETY: the caller's contract.
    let r = unsafe { unpack(names, names_len, n, &mut v) };
    if r != NROS_CPP_RET_OK {
        return r;
    }
    let sent = match service(service_code) {
        Some(ParameterService::Get) => c.send_get(&v),
        Some(ParameterService::GetTypes) => c.send_get_types(&v),
        Some(ParameterService::Describe) => c.send_describe(&v),
        _ => return NROS_CPP_RET_INVALID_ARGUMENT,
    };
    finish_send(sent, seq)
}

/// Send `list_parameters` for the `n` prefixes packed as
/// [`nros_cpp_parameter_client_send_names`] packs names, `depth` levels deep
/// (0: all).
///
/// # Safety
/// As [`nros_cpp_parameter_client_send_names`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nros_cpp_parameter_client_send_list(
    storage: *mut c_void,
    prefixes: *const c_char,
    prefixes_len: usize,
    n: usize,
    depth: u64,
    seq: *mut i64,
) -> nros_cpp_ret_t {
    // SAFETY: the caller's contract.
    let Some(c) = (unsafe { client(storage) }) else {
        return NROS_CPP_RET_INVALID_ARGUMENT;
    };
    let mut v = heapless::Vec::<&str, MAX_NAMES>::new();
    // SAFETY: the caller's contract.
    let r = unsafe { unpack(prefixes, prefixes_len, n, &mut v) };
    if r != NROS_CPP_RET_OK {
        return r;
    }
    finish_send(c.send_list(&v, depth), seq)
}

/// Send `set_parameters` (`atomically` false) or
/// `set_parameters_atomically` (true) for `n` parameters, each filled in by
/// `next` as the request is written.
///
/// # Safety
/// `storage` holds a live client; `next` is a function (never null) that
/// fills each entry with pointers valid as its type requires until this
/// returns; `seq` is null or writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nros_cpp_parameter_client_send_set(
    storage: *mut c_void,
    atomically: bool,
    n: usize,
    next: nros_cpp_param_in_cb_t,
    ctx: *mut c_void,
    seq: *mut i64,
) -> nros_cpp_ret_t {
    // SAFETY: the caller's contract.
    let Some(c) = (unsafe { client(storage) }) else {
        return NROS_CPP_RET_INVALID_ARGUMENT;
    };
    // Why a parameter was refused, so the send's own error does not hide it.
    let mut refused = NROS_CPP_RET_OK;
    let sent = c.send_set_each(atomically, n, |i, w| {
        let mut p = nros_cpp_param_in_t {
            name: core::ptr::null(),
            param_type: parameter_type::NOT_SET,
            bool_value: false,
            integer_value: 0,
            double_value: 0.0,
            string_value: core::ptr::null(),
            byte_array: core::ptr::null(),
            bool_array: core::ptr::null(),
            integer_array: core::ptr::null(),
            double_array: core::ptr::null(),
            string_array: core::ptr::null(),
            string_stride: 0,
            array_len: 0,
        };
        // SAFETY: a C callback the caller handed over, given a writable entry.
        if !unsafe { next(i, &mut p, ctx) } {
            refused = NROS_CPP_RET_INVALID_ARGUMENT;
            return Err(SerError::BufferTooSmall);
        }
        // One parameter's string-array elements, borrowed for its write.
        let mut list = heapless::Vec::<&str, { nros_params::MAX_STRING_ARRAY_LEN }>::new();
        if p.param_type == parameter_type::STRING_ARRAY {
            // SAFETY: the entry's string array is as its contract says.
            let r = unsafe { strided(&p, &mut list) };
            if r != NROS_CPP_RET_OK {
                refused = r;
                return Err(SerError::BufferTooSmall);
            }
        }
        // SAFETY: null-terminated by the caller's contract.
        let Some(name) = (unsafe { cstr_to_str(p.name) }) else {
            refused = NROS_CPP_RET_INVALID_ARGUMENT;
            return Err(SerError::BufferTooSmall);
        };
        // SAFETY: the selected member is valid by the caller's contract.
        let Some(value) = (unsafe { value_in(&p, &list) }) else {
            refused = NROS_CPP_RET_INVALID_ARGUMENT;
            return Err(SerError::BufferTooSmall);
        };
        write_parameter(w, name, &value)
    });
    if refused != NROS_CPP_RET_OK {
        return refused;
    }
    finish_send(sent, seq)
}

/// The string-array elements of `p`, into `out`.
///
/// # Safety
/// `p.string_array` holds `p.array_len` null-terminated strings
/// `p.string_stride` bytes apart, which outlive what `out` is used for.
unsafe fn strided<const N: usize>(
    p: &nros_cpp_param_in_t,
    out: &mut heapless::Vec<&str, N>,
) -> nros_cpp_ret_t {
    if p.array_len == 0 {
        return NROS_CPP_RET_OK;
    }
    if p.string_array.is_null() {
        return NROS_CPP_RET_INVALID_ARGUMENT;
    }
    if p.array_len > N {
        return NROS_CPP_RET_EXCEEDS_BOUND;
    }
    for j in 0..p.array_len {
        // SAFETY: element `j` is `j * stride` bytes past the first, by the
        // caller's contract, and null-terminated.
        let Some(s) = (unsafe { cstr_to_str(p.string_array.add(j * p.string_stride)) }) else {
            return NROS_CPP_RET_INVALID_ARGUMENT;
        };
        // `array_len <= N`, checked above.
        let _ = out.push(s);
    }
    NROS_CPP_RET_OK
}

/// # Safety
/// The pointer the type selects is valid for `array_len` elements, or
/// null-terminated for a string, and outlives `'a`.
unsafe fn value_in<'a>(p: &nros_cpp_param_in_t, strings: &'a [&'a str]) -> Option<ValueRef<'a>> {
    use parameter_type as t;
    let n = p.array_len;
    // An empty array may come with a null pointer; any other is read.
    let ok = |ptr: *const u8| n == 0 || !ptr.is_null();
    Some(match p.param_type {
        t::NOT_SET => ValueRef::NotSet,
        t::BOOL => ValueRef::Bool(p.bool_value),
        t::INTEGER => ValueRef::Integer(p.integer_value),
        t::DOUBLE => ValueRef::Double(p.double_value),
        // SAFETY: null-terminated by the caller's contract.
        t::STRING => ValueRef::String(unsafe { cstr_to_str(p.string_value) }?),
        t::BYTE_ARRAY if ok(p.byte_array) => ValueRef::ByteArray(if n == 0 {
            &[]
        } else {
            // SAFETY: `n` readable elements by the caller's contract.
            unsafe { core::slice::from_raw_parts(p.byte_array, n) }
        }),
        t::BOOL_ARRAY if ok(p.bool_array.cast()) => ValueRef::BoolArray(if n == 0 {
            &[]
        } else {
            // SAFETY: as above.
            unsafe { core::slice::from_raw_parts(p.bool_array, n) }
        }),
        t::INTEGER_ARRAY if ok(p.integer_array.cast()) => ValueRef::IntegerArray(if n == 0 {
            &[]
        } else {
            // SAFETY: as above.
            unsafe { core::slice::from_raw_parts(p.integer_array, n) }
        }),
        t::DOUBLE_ARRAY if ok(p.double_array.cast()) => ValueRef::DoubleArray(if n == 0 {
            &[]
        } else {
            // SAFETY: as above.
            unsafe { core::slice::from_raw_parts(p.double_array, n) }
        }),
        t::STRING_ARRAY => ValueRef::StringArray(strings),
        _ => return None,
    })
}

fn finish_send(sent: Result<i64, ParameterClientError>, seq: *mut i64) -> nros_cpp_ret_t {
    match sent {
        Ok(s) => {
            if !seq.is_null() {
                // SAFETY: non-null and writable by the caller's contract.
                unsafe { *seq = s };
            }
            NROS_CPP_RET_OK
        }
        Err(e) => client_ret(e),
    }
}

/// Take `service`'s reply, if it has come, copying its bytes into `out`.
///
/// `*taken` is true when a reply was taken; then `*len` is its size. Read it
/// with the `nros_cpp_param_reply_*` functions, for as long as `out` holds
/// it. A reply that did not fit the client's buffer is
/// `NROS_CPP_RET_EXCEEDS_BOUND`, logged naming `NROS_PARAMS_CLIENT_REPLY_BYTES`,
/// and so is one larger than `cap`; either way the request is then over.
///
/// # Safety
/// `storage` holds a live client; `out` is writable for `cap` bytes; `len`
/// and `taken` are writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nros_cpp_parameter_client_take(
    storage: *mut c_void,
    service_code: u8,
    out: *mut u8,
    cap: usize,
    len: *mut usize,
    taken: *mut bool,
) -> nros_cpp_ret_t {
    // SAFETY: the caller's contract.
    let Some(c) = (unsafe { client(storage) }) else {
        return NROS_CPP_RET_INVALID_ARGUMENT;
    };
    let Some(svc) = service(service_code) else {
        return NROS_CPP_RET_INVALID_ARGUMENT;
    };
    if taken.is_null() || len.is_null() || out.is_null() {
        return NROS_CPP_RET_INVALID_ARGUMENT;
    }
    // SAFETY: non-null and writable.
    unsafe { *taken = false };
    let bytes = match c.try_take(svc) {
        Ok(Some(b)) => b,
        Ok(None) => return NROS_CPP_RET_OK,
        Err(e) => return client_ret(e),
    };
    if bytes.len() > cap {
        return NROS_CPP_RET_EXCEEDS_BOUND;
    }
    // SAFETY: `out` is writable for `cap >= bytes.len()` bytes and is not
    // the client's own buffer; `len` and `taken` are writable.
    unsafe {
        core::ptr::copy_nonoverlapping(bytes.as_ptr(), out, bytes.len());
        *len = bytes.len();
        *taken = true;
    }
    NROS_CPP_RET_OK
}

/// Forget `service`'s outstanding request, so another may be sent; its late
/// reply is dropped.
///
/// # Safety
/// `storage` holds a live client.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nros_cpp_parameter_client_abandon(
    storage: *mut c_void,
    service_code: u8,
) -> nros_cpp_ret_t {
    // SAFETY: the caller's contract.
    match ((unsafe { client(storage) }), service(service_code)) {
        (Some(c), Some(s)) => {
            c.abandon(s);
            NROS_CPP_RET_OK
        }
        _ => NROS_CPP_RET_INVALID_ARGUMENT,
    }
}

// ---------------------------------------------------------------------------
// Reading a taken reply, from the bytes the caller holds
// ---------------------------------------------------------------------------

/// # Safety
/// `bytes` is readable for `len` bytes, which outlive `'a`.
unsafe fn reply<'a>(bytes: *const u8, len: usize) -> Option<&'a [u8]> {
    if bytes.is_null() {
        return None;
    }
    // SAFETY: the caller's contract.
    Some(unsafe { core::slice::from_raw_parts(bytes, len) })
}

/// Check a reply to `service_code` and count it: values (GET), types
/// (GET_TYPES), results (SET; 1 for SET_ATOMICALLY), descriptors (DESCRIBE),
/// or names in `*count` and prefixes in `*count2` (LIST). A malformed reply
/// is `NROS_CPP_RET_ERROR`.
///
/// # Safety
/// `bytes` is readable for `len` bytes; `count` is writable; `count2` is
/// null or writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nros_cpp_param_reply_count(
    service_code: u8,
    bytes: *const u8,
    len: usize,
    count: *mut usize,
    count2: *mut usize,
) -> nros_cpp_ret_t {
    // SAFETY: the caller's contract.
    let (Some(b), Some(svc), false) = (
        (unsafe { reply(bytes, len) }),
        service(service_code),
        count.is_null(),
    ) else {
        return NROS_CPP_RET_INVALID_ARGUMENT;
    };
    let mut second = 0;
    let first = match svc {
        ParameterService::Get => GetParametersReply::parse(b, usize::MAX).map(|r| r.len()),
        ParameterService::GetTypes => parse_get_types_reply(b, usize::MAX).map(<[u8]>::len),
        ParameterService::Set => SetParametersReply::parse(b, usize::MAX).map(|r| r.len()),
        ParameterService::SetAtomically => parse_set_atomically_reply(b).map(|_| 1),
        ParameterService::List => ListParametersReply::parse(b, usize::MAX).map(|r| {
            second = r.prefixes.len();
            r.names.len()
        }),
        ParameterService::Describe => {
            DescribeParametersReply::parse(b, usize::MAX).map(|r| r.len())
        }
    };
    let Ok(first) = first else {
        return NROS_CPP_RET_ERROR;
    };
    // SAFETY: writable by the caller's contract (`count2` when non-null).
    unsafe {
        *count = first;
        if !count2.is_null() {
            *count2 = second;
        }
    }
    NROS_CPP_RET_OK
}

/// Call `on_item` once with value `index` of a `get_parameters` reply.
/// `NROS_CPP_RET_NOT_FOUND` past the last; `NROS_CPP_RET_ERROR` for a
/// malformed reply.
///
/// # Safety
/// `bytes` is readable for `len` bytes; `on_item` is a function, never null.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nros_cpp_param_reply_value_at(
    bytes: *const u8,
    len: usize,
    index: usize,
    on_item: nros_cpp_param_item_cb_t,
    ctx: *mut c_void,
) -> nros_cpp_ret_t {
    // SAFETY: the caller's contract.
    let Some(b) = (unsafe { reply(bytes, len) }) else {
        return NROS_CPP_RET_INVALID_ARGUMENT;
    };
    let Ok(r) = GetParametersReply::parse(b, usize::MAX) else {
        return NROS_CPP_RET_ERROR;
    };
    let Some(v) = r.iter().nth(index) else {
        return NROS_CPP_RET_NOT_FOUND;
    };
    let item = item_of(&v);
    // SAFETY: a C callback the caller handed over; `item` and the view it
    // points at live across the call.
    unsafe { on_item(index, &item, ctx) };
    NROS_CPP_RET_OK
}

/// Result `index` of a `set_parameters` reply (`service_code` SET), or the
/// one of a `set_parameters_atomically` reply (SET_ATOMICALLY, index 0):
/// `*successful`, and `*reason` + `*reason_len` pointing into `bytes`.
///
/// # Safety
/// `bytes` is readable for `len` bytes; the three outputs are writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nros_cpp_param_reply_result_at(
    service_code: u8,
    bytes: *const u8,
    len: usize,
    index: usize,
    successful: *mut bool,
    reason: *mut *const c_char,
    reason_len: *mut usize,
) -> nros_cpp_ret_t {
    // SAFETY: the caller's contract.
    let Some(b) = (unsafe { reply(bytes, len) }) else {
        return NROS_CPP_RET_INVALID_ARGUMENT;
    };
    if successful.is_null() || reason.is_null() || reason_len.is_null() {
        return NROS_CPP_RET_INVALID_ARGUMENT;
    }
    let found: Result<Option<SetResultView<'_>>, _> = match service(service_code) {
        Some(ParameterService::Set) => {
            SetParametersReply::parse(b, usize::MAX).map(|r| r.iter().nth(index))
        }
        Some(ParameterService::SetAtomically) => {
            parse_set_atomically_reply(b).map(|r| (index == 0).then_some(r))
        }
        _ => return NROS_CPP_RET_INVALID_ARGUMENT,
    };
    match found {
        Err(_) => NROS_CPP_RET_ERROR,
        Ok(None) => NROS_CPP_RET_NOT_FOUND,
        Ok(Some(r)) => {
            // SAFETY: writable by the caller's contract; `reason` borrows `bytes`.
            unsafe {
                *successful = r.successful;
                *reason = r.reason.as_ptr().cast();
                *reason_len = r.reason.len();
            }
            NROS_CPP_RET_OK
        }
    }
}

/// Name (`is_prefix` false) or prefix (true) `index` of a `list_parameters`
/// reply: `*text` + `*text_len`, pointing into `bytes`.
///
/// # Safety
/// `bytes` is readable for `len` bytes; `text` and `text_len` are writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nros_cpp_param_reply_text_at(
    bytes: *const u8,
    len: usize,
    is_prefix: bool,
    index: usize,
    text: *mut *const c_char,
    text_len: *mut usize,
) -> nros_cpp_ret_t {
    // SAFETY: the caller's contract.
    let Some(b) = (unsafe { reply(bytes, len) }) else {
        return NROS_CPP_RET_INVALID_ARGUMENT;
    };
    if text.is_null() || text_len.is_null() {
        return NROS_CPP_RET_INVALID_ARGUMENT;
    }
    let Ok(r) = ListParametersReply::parse(b, usize::MAX) else {
        return NROS_CPP_RET_ERROR;
    };
    let seq = if is_prefix { r.prefixes } else { r.names };
    let Some(s) = seq.iter().nth(index) else {
        return NROS_CPP_RET_NOT_FOUND;
    };
    // SAFETY: writable by the caller's contract; `s` borrows `bytes`.
    unsafe {
        *text = s.as_ptr().cast();
        *text_len = s.len();
    }
    NROS_CPP_RET_OK
}

/// Type code `index` of a `get_parameter_types` reply, into `*type_code`.
///
/// # Safety
/// `bytes` is readable for `len` bytes; `type_code` is writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nros_cpp_param_reply_type_at(
    bytes: *const u8,
    len: usize,
    index: usize,
    type_code: *mut u8,
) -> nros_cpp_ret_t {
    // SAFETY: the caller's contract.
    let (Some(b), false) = ((unsafe { reply(bytes, len) }), type_code.is_null()) else {
        return NROS_CPP_RET_INVALID_ARGUMENT;
    };
    let Ok(codes) = parse_get_types_reply(b, usize::MAX) else {
        return NROS_CPP_RET_ERROR;
    };
    let Some(code) = codes.get(index) else {
        return NROS_CPP_RET_NOT_FOUND;
    };
    // SAFETY: writable by the caller's contract.
    unsafe { *type_code = *code };
    NROS_CPP_RET_OK
}

/// One `rcl_interfaces/msg/ParameterDescriptor` of a `describe_parameters`
/// reply, as C++ reads it. The texts point into the reply bytes (each
/// `*_len` bytes, NUL-terminated as the wire carries them). A range is
/// present when its `has_*` flag is set.
#[repr(C)]
pub struct nros_cpp_param_descriptor_t {
    /// The parameter's name.
    pub name: *const c_char,
    /// Its length in bytes.
    pub name_len: usize,
    /// `rcl_interfaces/msg/ParameterType` code.
    pub param_type: u8,
    /// Its description.
    pub description: *const c_char,
    /// Its length in bytes.
    pub description_len: usize,
    /// Its free-text constraints.
    pub additional_constraints: *const c_char,
    /// Its length in bytes.
    pub additional_constraints_len: usize,
    /// Every write after the declaration is refused.
    pub read_only: bool,
    /// The parameter may change type.
    pub dynamic_typing: bool,
    /// A floating-point range is present.
    pub has_floating_point_range: bool,
    /// Its lower bound.
    pub floating_point_from: f64,
    /// Its upper bound.
    pub floating_point_to: f64,
    /// Its step (0: any value in the range).
    pub floating_point_step: f64,
    /// An integer range is present.
    pub has_integer_range: bool,
    /// Its lower bound.
    pub integer_from: i64,
    /// Its upper bound.
    pub integer_to: i64,
    /// Its step (0: any value in the range).
    pub integer_step: u64,
}

/// Descriptor `index` of a `describe_parameters` reply, into `*out`, its
/// texts pointing into `bytes`. `NROS_CPP_RET_NOT_FOUND` past the last;
/// `NROS_CPP_RET_ERROR` for a malformed reply.
///
/// # Safety
/// `bytes` is readable for `len` bytes; `out` is writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nros_cpp_param_reply_descriptor_at(
    bytes: *const u8,
    len: usize,
    index: usize,
    out: *mut nros_cpp_param_descriptor_t,
) -> nros_cpp_ret_t {
    // SAFETY: the caller's contract.
    let (Some(b), false) = ((unsafe { reply(bytes, len) }), out.is_null()) else {
        return NROS_CPP_RET_INVALID_ARGUMENT;
    };
    let Ok(r) = DescribeParametersReply::parse(b, usize::MAX) else {
        return NROS_CPP_RET_ERROR;
    };
    let Some(d) = r.iter().nth(index) else {
        return NROS_CPP_RET_NOT_FOUND;
    };
    let (fp, fp_from, fp_to, fp_step) = match d.floating_point_range {
        Some((f, t, s)) => (true, f, t, s),
        None => (false, 0.0, 0.0, 0.0),
    };
    let (ir, ir_from, ir_to, ir_step) = match d.integer_range {
        Some((f, t, s)) => (true, f, t, s),
        None => (false, 0, 0, 0),
    };
    let desc = nros_cpp_param_descriptor_t {
        name: d.name.as_ptr().cast(),
        name_len: d.name.len(),
        param_type: d.type_id,
        description: d.description.as_ptr().cast(),
        description_len: d.description.len(),
        additional_constraints: d.additional_constraints.as_ptr().cast(),
        additional_constraints_len: d.additional_constraints.len(),
        read_only: d.read_only,
        dynamic_typing: d.dynamic_typing,
        has_floating_point_range: fp,
        floating_point_from: fp_from,
        floating_point_to: fp_to,
        floating_point_step: fp_step,
        has_integer_range: ir,
        integer_from: ir_from,
        integer_to: ir_to,
        integer_step: ir_step,
    };
    // SAFETY: writable by the caller's contract; the texts borrow `bytes`.
    unsafe { out.write(desc) };
    NROS_CPP_RET_OK
}

fn item_of(v: &ValueView<'_>) -> nros_cpp_param_item_t {
    let mut item = nros_cpp_param_item_t {
        param_type: v.type_id,
        bool_value: false,
        integer_value: 0,
        double_value: 0.0,
        string_value: core::ptr::null(),
        string_len: 0,
        byte_array: core::ptr::null(),
        array_len: 0,
        view: (v as *const ValueView<'_>).cast(),
    };
    match v.get() {
        ValueKind::NotSet => {}
        ValueKind::Bool(b) => item.bool_value = b,
        ValueKind::Integer(i) => item.integer_value = i,
        ValueKind::Double(d) => item.double_value = d,
        ValueKind::String(s) => {
            item.string_value = s.as_ptr().cast();
            item.string_len = s.len();
        }
        ValueKind::ByteArray(b) | ValueKind::BoolArray(b) => {
            item.byte_array = b.as_ptr();
            item.array_len = b.len();
        }
        ValueKind::IntegerArray(a) => item.array_len = a.len(),
        ValueKind::DoubleArray(a) => item.array_len = a.len(),
        ValueKind::StringArray(a) => item.array_len = a.len(),
    }
    item
}

/// # Safety
/// `item` is the one a callback is running with.
unsafe fn view_of<'a>(item: *const nros_cpp_param_item_t) -> Option<&'a ValueView<'a>> {
    // SAFETY: the caller's contract: the view outlives the callback.
    unsafe {
        item.as_ref()
            .and_then(|i| (i.view as *const ValueView<'a>).as_ref())
    }
}

/// Element `i` of an integer array item; 0 out of range or for another type.
///
/// # Safety
/// `item` is the item a callback is running with.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nros_cpp_param_item_integer_at(
    item: *const nros_cpp_param_item_t,
    i: usize,
) -> i64 {
    // SAFETY: the caller's contract.
    match unsafe { view_of(item) }.map(|v| v.get()) {
        Some(ValueKind::IntegerArray(a)) => a.get(i).unwrap_or(0),
        _ => 0,
    }
}

/// Element `i` of a double array item; 0.0 out of range or for another type.
///
/// # Safety
/// As [`nros_cpp_param_item_integer_at`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nros_cpp_param_item_double_at(
    item: *const nros_cpp_param_item_t,
    i: usize,
) -> f64 {
    // SAFETY: the caller's contract.
    match unsafe { view_of(item) }.map(|v| v.get()) {
        Some(ValueKind::DoubleArray(a)) => a.get(i).unwrap_or(0.0),
        _ => 0.0,
    }
}

/// Element `i` of a string array item, as a pointer and `*len` bytes; null
/// out of range or for another type.
///
/// # Safety
/// As [`nros_cpp_param_item_integer_at`]; `len` is writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nros_cpp_param_item_string_at(
    item: *const nros_cpp_param_item_t,
    i: usize,
    len: *mut usize,
) -> *const c_char {
    if len.is_null() {
        return core::ptr::null();
    }
    // SAFETY: the caller's contract.
    let s = match unsafe { view_of(item) }.map(|v| v.get()) {
        Some(ValueKind::StringArray(a)) => a.iter().nth(i),
        _ => None,
    };
    // SAFETY: non-null and writable.
    unsafe { *len = s.map_or(0, str::len) };
    s.map_or(core::ptr::null(), |s| s.as_ptr().cast())
}

// `param-client` is restated although the module is already behind it: the
// feature-lanes gate reads the cfg on the test site alone.
#[cfg(all(test, feature = "param-client"))]
mod tests {
    use super::*;
    use nros_node::CdrWriter;

    /// A `describe_parameters` reply of one descriptor with a floating-point
    /// range and no integer range, written field by field.
    fn describe_reply(buf: &mut [u8]) -> usize {
        let mut w = CdrWriter::new_with_header(buf).unwrap();
        w.write_sequence_len(1).unwrap();
        w.write_string("speed").unwrap();
        w.write_u8(parameter_type::DOUBLE).unwrap();
        w.write_string("wheel speed").unwrap();
        w.write_string("m/s").unwrap();
        w.write_bool(true).unwrap();
        w.write_bool(false).unwrap();
        w.write_sequence_len(1).unwrap();
        w.write_f64(0.0).unwrap();
        w.write_f64(10.0).unwrap();
        w.write_f64(0.5).unwrap();
        w.write_sequence_len(0).unwrap();
        w.position()
    }

    fn text(p: *const c_char, n: usize) -> &'static str {
        // SAFETY: the test's reply outlives every read of it (leaked below).
        core::str::from_utf8(unsafe { core::slice::from_raw_parts(p.cast::<u8>(), n) }).unwrap()
    }

    #[test]
    fn a_descriptor_reads_back_every_field_from_the_callers_bytes() {
        let buf: &'static mut [u8] = std::vec![0u8; 256].leak();
        let len = describe_reply(buf);
        let mut count = 0usize;
        // SAFETY: `buf` holds `len` bytes; `count` is writable.
        let r = unsafe {
            nros_cpp_param_reply_count(
                NROS_CPP_PARAM_SERVICE_DESCRIBE,
                buf.as_ptr(),
                len,
                &mut count,
                core::ptr::null_mut(),
            )
        };
        assert_eq!((r, count), (NROS_CPP_RET_OK, 1));
        let mut d = core::mem::MaybeUninit::<nros_cpp_param_descriptor_t>::uninit();
        // SAFETY: as above; `d` is writable.
        let r = unsafe { nros_cpp_param_reply_descriptor_at(buf.as_ptr(), len, 0, d.as_mut_ptr()) };
        assert_eq!(r, NROS_CPP_RET_OK);
        // SAFETY: written on OK.
        let d = unsafe { d.assume_init() };
        assert_eq!(text(d.name, d.name_len), "speed");
        assert_eq!(d.param_type, parameter_type::DOUBLE);
        assert_eq!(text(d.description, d.description_len), "wheel speed");
        assert_eq!(
            text(d.additional_constraints, d.additional_constraints_len),
            "m/s"
        );
        assert!(d.read_only && !d.dynamic_typing);
        assert!(d.has_floating_point_range && !d.has_integer_range);
        assert_eq!(
            (
                d.floating_point_from,
                d.floating_point_to,
                d.floating_point_step
            ),
            (0.0, 10.0, 0.5)
        );
        let mut out = core::mem::MaybeUninit::<nros_cpp_param_descriptor_t>::uninit();
        // SAFETY: as above.
        let past =
            unsafe { nros_cpp_param_reply_descriptor_at(buf.as_ptr(), len, 1, out.as_mut_ptr()) };
        assert_eq!(past, NROS_CPP_RET_NOT_FOUND);
        // A cut reply is malformed, not read short.
        // SAFETY: as above.
        let cut = unsafe {
            nros_cpp_param_reply_descriptor_at(buf.as_ptr(), len - 4, 0, out.as_mut_ptr())
        };
        assert_eq!(cut, NROS_CPP_RET_ERROR);
    }
}
