//! Minimal Win32 FFI for Job Objects (`KILL_ON_JOB_CLOSE`, memory/process caps,
//! UI restrictions) and Restricted Token + Low Integrity (`S-1-16-4096`) process
//! creation without adding external crates.

use std::ffi::{c_void, OsStr};
use std::io::Read;
use std::mem::{size_of, zeroed};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle};
use std::os::windows::process::ExitStatusExt;
use std::path::Path;
use std::process::{Child, ExitStatus, Output};
use std::ptr::{null, null_mut};

use crate::{SandboxError, SandboxLimits};

type Handle = *mut c_void;
type Bool = i32;
type Dword = u32;

const INVALID_HANDLE_VALUE: Handle = (-1isize) as Handle;
const JOB_OBJECT_BASIC_UI_RESTRICTIONS: u32 = 4;
const JOB_OBJECT_EXTENDED_LIMIT_INFORMATION: u32 = 9;
const JOB_OBJECT_LIMIT_ACTIVE_PROCESS: Dword = 0x0000_0008;
const JOB_OBJECT_LIMIT_PROCESS_MEMORY: Dword = 0x0000_0100;
const JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE: Dword = 0x0000_2000;
const JOB_OBJECT_UILIMIT_ALL: Dword =
    0x0000_0001 | 0x0000_0002 | 0x0000_0004 | 0x0000_0010 | 0x0000_0020 | 0x0000_0040 | 0x0000_0080;

const TOKEN_ASSIGN_PRIMARY: Dword = 0x0001;
const TOKEN_DUPLICATE: Dword = 0x0002;
const TOKEN_QUERY: Dword = 0x0008;
const TOKEN_ADJUST_DEFAULT: Dword = 0x0080;
const DISABLE_MAX_PRIVILEGE: Dword = 0x1;
const TOKEN_INTEGRITY_LEVEL: u32 = 25;
const SE_GROUP_INTEGRITY: Dword = 0x0000_0020;

const CREATE_SUSPENDED: Dword = 0x0000_0004;
const CREATE_NO_WINDOW: Dword = 0x0800_0000;
const STARTF_USESTDHANDLES: Dword = 0x0000_0100;
const HANDLE_FLAG_INHERIT: Dword = 0x0000_0001;
const WAIT_TIMEOUT: Dword = 0x0000_0102;
const CREATE_NEW_PROCESS_GROUP: Dword = 0x0000_0200;
const CREATE_BREAKAWAY_FROM_JOB: Dword = 0x0100_0000;
const ERROR_ACCESS_DENIED: Dword = 5;
const GENERIC_WRITE: Dword = 0x4000_0000;
const CREATE_NEW: Dword = 1;
const FILE_ATTRIBUTE_NORMAL: Dword = 0x80;
const SDDL_REVISION_1: Dword = 1;

#[repr(C)]
struct SecurityAttributes {
    n_length: Dword,
    lp_security_descriptor: *mut c_void,
    b_inherit_handle: Bool,
}

#[repr(C)]
struct JobObjectBasicLimitInformation {
    per_process_user_time_limit: i64,
    per_job_user_time_limit: i64,
    limit_flags: Dword,
    minimum_working_set_size: usize,
    maximum_working_set_size: usize,
    active_process_limit: Dword,
    affinity: usize,
    priority_class: Dword,
    scheduling_class: Dword,
}

#[repr(C)]
struct IoCounters {
    read_operation_count: u64,
    write_operation_count: u64,
    other_operation_count: u64,
    read_transfer_count: u64,
    write_transfer_count: u64,
    other_transfer_count: u64,
}

#[repr(C)]
struct JobObjectExtendedLimitInformation {
    basic_limit_information: JobObjectBasicLimitInformation,
    io_info: IoCounters,
    process_memory_limit: usize,
    job_memory_limit: usize,
    peak_process_memory_used: usize,
    peak_job_memory_used: usize,
}

#[repr(C)]
struct JobObjectBasicUiRestrictions {
    ui_restrictions_class: Dword,
}

#[repr(C)]
struct SidAndAttributes {
    sid: *mut c_void,
    attributes: Dword,
}

#[repr(C)]
struct TokenMandatoryLabel {
    label: SidAndAttributes,
}

#[repr(C)]
struct StartupInfoW {
    cb: Dword,
    lp_reserved: *mut u16,
    lp_desktop: *mut u16,
    lp_title: *mut u16,
    dw_x: Dword,
    dw_y: Dword,
    dw_x_size: Dword,
    dw_y_size: Dword,
    dw_x_count_chars: Dword,
    dw_y_count_chars: Dword,
    dw_fill_attribute: Dword,
    dw_flags: Dword,
    w_show_window: u16,
    cb_reserved2: u16,
    lp_reserved2: *mut u8,
    h_std_input: Handle,
    h_std_output: Handle,
    h_std_error: Handle,
}

#[repr(C)]
struct ProcessInformation {
    h_process: Handle,
    h_thread: Handle,
    dw_process_id: Dword,
    dw_thread_id: Dword,
}

#[link(name = "kernel32")]
extern "system" {
    fn GetLastError() -> Dword;
    fn CloseHandle(h_object: Handle) -> Bool;
    fn LocalFree(h_mem: *mut c_void) -> *mut c_void;
    fn GetCurrentProcess() -> Handle;
    fn CreateJobObjectW(lp_job_attributes: *const c_void, lp_name: *const u16) -> Handle;
    fn SetInformationJobObject(
        h_job: Handle,
        job_object_information_class: u32,
        lp_job_object_information: *const c_void,
        cb_job_object_information_length: Dword,
    ) -> Bool;
    fn AssignProcessToJobObject(h_job: Handle, h_process: Handle) -> Bool;
    fn CreatePipe(
        h_read_pipe: *mut Handle,
        h_write_pipe: *mut Handle,
        lp_pipe_attributes: *const SecurityAttributes,
        n_size: Dword,
    ) -> Bool;
    fn SetHandleInformation(h_object: Handle, dw_mask: Dword, dw_flags: Dword) -> Bool;
    fn ResumeThread(h_thread: Handle) -> Dword;
    fn WaitForSingleObject(h_handle: Handle, dw_milliseconds: Dword) -> Dword;
    fn TerminateProcess(h_process: Handle, u_exit_code: u32) -> Bool;
    fn GetExitCodeProcess(h_process: Handle, lp_exit_code: *mut Dword) -> Bool;
    fn CreateProcessW(
        lp_application_name: *const u16,
        lp_command_line: *mut u16,
        lp_process_attributes: *const c_void,
        lp_thread_attributes: *const c_void,
        b_inherit_handles: Bool,
        dw_creation_flags: Dword,
        lp_environment: *const c_void,
        lp_current_directory: *const u16,
        lp_startup_info: *const StartupInfoW,
        lp_process_information: *mut ProcessInformation,
    ) -> Bool;
    fn CreateFileW(
        lp_file_name: *const u16,
        dw_desired_access: Dword,
        dw_share_mode: Dword,
        lp_security_attributes: *const SecurityAttributes,
        dw_creation_disposition: Dword,
        dw_flags_and_attributes: Dword,
        h_template_file: Handle,
    ) -> Handle;
}

#[link(name = "advapi32")]
extern "system" {
    fn OpenProcessToken(
        process_handle: Handle,
        desired_access: Dword,
        token_handle: *mut Handle,
    ) -> Bool;
    fn CreateRestrictedToken(
        existing_token_handle: Handle,
        flags: Dword,
        disable_sid_count: Dword,
        sids_to_disable: *const c_void,
        delete_privilege_count: Dword,
        privileges_to_delete: *const c_void,
        restricted_sid_count: Dword,
        sids_to_restrict: *const c_void,
        new_token_handle: *mut Handle,
    ) -> Bool;
    fn ConvertStringSidToSidW(string_sid: *const u16, sid: *mut *mut c_void) -> Bool;
    fn ConvertStringSecurityDescriptorToSecurityDescriptorW(
        string_security_descriptor: *const u16,
        string_sd_revision: Dword,
        security_descriptor: *mut *mut c_void,
        security_descriptor_size: *mut Dword,
    ) -> Bool;
    fn GetLengthSid(p_sid: *mut c_void) -> Dword;
    fn SetTokenInformation(
        token_handle: Handle,
        token_information_class: u32,
        token_information: *const c_void,
        token_information_length: Dword,
    ) -> Bool;
    fn CreateProcessAsUserW(
        h_token: Handle,
        lp_application_name: *const u16,
        lp_command_line: *mut u16,
        lp_process_attributes: *const c_void,
        lp_thread_attributes: *const c_void,
        b_inherit_handles: Bool,
        dw_creation_flags: Dword,
        lp_environment: *const c_void,
        lp_current_directory: *const u16,
        lp_startup_info: *const StartupInfoW,
        lp_process_information: *mut ProcessInformation,
    ) -> Bool;
}

fn last_err(op: &str) -> SandboxError {
    // SAFETY: GetLastError has no preconditions.
    let code = unsafe { GetLastError() };
    SandboxError(format!("{op} failed (Win32 error {code})"))
}

fn to_wide(s: &OsStr) -> Vec<u16> {
    s.encode_wide().chain(std::iter::once(0)).collect()
}

pub struct WinJob {
    handle: Handle,
}

// SAFETY: A Win32 Job Object handle can be moved across threads; Drop closes it once.
unsafe impl Send for WinJob {}

impl WinJob {
    pub fn create(limits: SandboxLimits) -> Result<Self, SandboxError> {
        // SAFETY: Passing null security attributes and unnamed job creates a private Job Object.
        let handle = unsafe { CreateJobObjectW(null(), null()) };
        if handle.is_null() || handle == INVALID_HANDLE_VALUE {
            return Err(last_err("CreateJobObjectW"));
        }
        let job = Self { handle };

        // SAFETY: Zero-initialized POD struct matching Win32 layout.
        let mut ext: JobObjectExtendedLimitInformation = unsafe { zeroed() };
        let mut flags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        if limits.max_memory_bytes > 0 {
            flags |= JOB_OBJECT_LIMIT_PROCESS_MEMORY;
            ext.process_memory_limit = limits.max_memory_bytes;
        }
        if limits.max_active_processes > 0 {
            flags |= JOB_OBJECT_LIMIT_ACTIVE_PROCESS;
            ext.basic_limit_information.active_process_limit = limits.max_active_processes;
        }
        ext.basic_limit_information.limit_flags = flags;

        // SAFETY: `job.handle` is valid and `ext` matches the requested info class.
        let ok = unsafe {
            SetInformationJobObject(
                job.handle,
                JOB_OBJECT_EXTENDED_LIMIT_INFORMATION,
                (&ext as *const JobObjectExtendedLimitInformation).cast(),
                size_of::<JobObjectExtendedLimitInformation>() as Dword,
            )
        };
        if ok == 0 {
            return Err(last_err("SetInformationJobObject(ExtendedLimit)"));
        }

        let ui = JobObjectBasicUiRestrictions {
            ui_restrictions_class: JOB_OBJECT_UILIMIT_ALL,
        };
        // SAFETY: `job.handle` is valid and `ui` matches `JOB_OBJECT_BASIC_UI_RESTRICTIONS`.
        let ok_ui = unsafe {
            SetInformationJobObject(
                job.handle,
                JOB_OBJECT_BASIC_UI_RESTRICTIONS,
                (&ui as *const JobObjectBasicUiRestrictions).cast(),
                size_of::<JobObjectBasicUiRestrictions>() as Dword,
            )
        };
        if ok_ui == 0 {
            return Err(last_err("SetInformationJobObject(UiRestrictions)"));
        }

        Ok(job)
    }

    pub fn assign_handle(&self, proc_handle: Handle) -> Result<(), SandboxError> {
        // SAFETY: Both `self.handle` and `proc_handle` are valid Win32 handles.
        let ok = unsafe { AssignProcessToJobObject(self.handle, proc_handle) };
        if ok == 0 {
            return Err(last_err("AssignProcessToJobObject"));
        }
        Ok(())
    }

    pub fn assign_child(&self, child: &Child) -> Result<(), SandboxError> {
        self.assign_handle(child.as_raw_handle().cast())
    }
}

impl Drop for WinJob {
    fn drop(&mut self) {
        if !self.handle.is_null() && self.handle != INVALID_HANDLE_VALUE {
            // SAFETY: Owned handle closed once on drop.
            unsafe {
                CloseHandle(self.handle);
            }
        }
    }
}

/// A process that was started by [`spawn_detached`].
pub struct WinDetached {
    handle: OwnedHandle,
    pub tied: bool,
}

impl WinDetached {
    pub fn exit_code(&self) -> Option<u32> {
        // SAFETY: The handle is owned and has the rights that CreateProcessW gives.
        if unsafe { WaitForSingleObject(self.handle.0, 0) } == WAIT_TIMEOUT {
            return None;
        }
        let mut code = 0;
        // SAFETY: As above, and `code` is valid for the write.
        unsafe { GetExitCodeProcess(self.handle.0, &mut code) };
        Some(code)
    }
}

/// See `crate::spawn_detached`.
pub fn spawn_detached(
    executable: &Path,
    args: &[&OsStr],
    cwd: &Path,
) -> Result<WinDetached, SandboxError> {
    let mut line = Vec::new();
    for (at, arg) in std::iter::once(executable.as_os_str())
        .chain(args.iter().copied())
        .enumerate()
    {
        if at != 0 {
            line.push(u16::from(b' '));
        }
        let text = arg
            .to_str()
            .ok_or_else(|| SandboxError(format!("{arg:?} is not Unicode")))?;
        line.extend(quote_win_arg(text).encode_utf16());
    }
    line.push(0);
    let (exe, cwd) = (to_wide(executable.as_os_str()), to_wide(cwd.as_os_str()));
    let start = |more: Dword| {
        // CreateProcessW may write to the line.
        let mut line = line.clone();
        // SAFETY: Zero is valid for all fields of these plain structs.
        let (mut startup, mut info): (StartupInfoW, ProcessInformation) =
            unsafe { (zeroed(), zeroed()) };
        startup.cb = size_of::<StartupInfoW>() as Dword;
        // SAFETY: All strings end with zero and outlive the call. No handle is
        // inherited, and the two that come back are owned right away.
        unsafe {
            let ok = CreateProcessW(
                exe.as_ptr(),
                line.as_mut_ptr(),
                null(),
                null(),
                0,
                // A console without a window, which its own children share.
                CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP | more,
                null(),
                cwd.as_ptr(),
                &startup,
                &mut info,
            );
            if ok == 0 {
                return Err(GetLastError());
            }
        }
        drop(OwnedHandle(info.h_thread));
        Ok(OwnedHandle(info.h_process))
    };
    let (started, tied) = match start(CREATE_BREAKAWAY_FROM_JOB) {
        Err(ERROR_ACCESS_DENIED) => (start(0), true),
        other => (other, false),
    };
    match started {
        Ok(handle) => Ok(WinDetached { handle, tied }),
        Err(code) => Err(SandboxError(format!(
            "CreateProcessW failed (Win32 error {code})"
        ))),
    }
}

/// See `crate::create_private`.
pub fn create_private(path: &Path) -> Result<std::fs::File, SandboxError> {
    // Medium integrity, and nobody below may read, write or run it.
    let label = to_wide(OsStr::new("S:(ML;;NRNWNX;;;ME)"));
    let mut descriptor: *mut c_void = null_mut();
    // SAFETY: The text ends with zero; the descriptor is freed below.
    let ok = unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            label.as_ptr(),
            SDDL_REVISION_1,
            &mut descriptor,
            null_mut(),
        )
    };
    if ok == 0 {
        return Err(last_err(
            "ConvertStringSecurityDescriptorToSecurityDescriptorW",
        ));
    }
    let attributes = SecurityAttributes {
        n_length: size_of::<SecurityAttributes>() as Dword,
        lp_security_descriptor: descriptor,
        b_inherit_handle: 0,
    };
    let name = to_wide(path.as_os_str());
    // SAFETY: `name` and `attributes` outlive the call.
    let handle = unsafe {
        CreateFileW(
            name.as_ptr(),
            GENERIC_WRITE,
            0,
            &attributes,
            CREATE_NEW,
            FILE_ATTRIBUTE_NORMAL,
            null_mut(),
        )
    };
    let result = if handle == INVALID_HANDLE_VALUE {
        Err(last_err("CreateFileW"))
    } else {
        // SAFETY: The handle is new, valid and owned by nobody else.
        Ok(unsafe { std::fs::File::from_raw_handle(handle.cast()) })
    };
    // SAFETY: Allocated by the conversion above, and not used any more.
    unsafe { LocalFree(descriptor) };
    result
}

struct OwnedHandle(Handle);

// SAFETY: A Win32 handle can be used from any thread, and is closed once.
unsafe impl Send for OwnedHandle {}

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        if !self.0.is_null() && self.0 != INVALID_HANDLE_VALUE {
            // SAFETY: Owned Win32 handle closed once.
            unsafe {
                CloseHandle(self.0);
            }
        }
    }
}

fn create_low_integrity_restricted_token() -> Result<OwnedHandle, SandboxError> {
    let mut cur_token: Handle = null_mut();
    // SAFETY: Opens current process token with requested access rights.
    let ok = unsafe {
        OpenProcessToken(
            GetCurrentProcess(),
            TOKEN_DUPLICATE | TOKEN_QUERY | TOKEN_ASSIGN_PRIMARY | TOKEN_ADJUST_DEFAULT,
            &mut cur_token,
        )
    };
    if ok == 0 {
        return Err(last_err("OpenProcessToken"));
    }
    let cur_token = OwnedHandle(cur_token);

    let mut restricted: Handle = null_mut();
    // SAFETY: Creates a restricted primary token with DISABLE_MAX_PRIVILEGE.
    let ok = unsafe {
        CreateRestrictedToken(
            cur_token.0,
            DISABLE_MAX_PRIVILEGE,
            0,
            null(),
            0,
            null(),
            0,
            null(),
            &mut restricted,
        )
    };
    if ok == 0 {
        return Err(last_err("CreateRestrictedToken"));
    }
    let restricted = OwnedHandle(restricted);

    // S-1-16-4096 = SECURITY_MANDATORY_LOW_RID (Low Integrity Level).
    let low_sid_str = to_wide(OsStr::new("S-1-16-4096"));
    let mut low_sid: *mut c_void = null_mut();
    // SAFETY: Converts well-known Low Integrity SID string to binary SID.
    let ok = unsafe { ConvertStringSidToSidW(low_sid_str.as_ptr(), &mut low_sid) };
    if ok == 0 {
        return Err(last_err("ConvertStringSidToSidW(Low)"));
    }

    let tml = TokenMandatoryLabel {
        label: SidAndAttributes {
            sid: low_sid,
            attributes: SE_GROUP_INTEGRITY,
        },
    };
    // SAFETY: `low_sid` is valid; size is `size_of::<TokenMandatoryLabel>() + GetLengthSid(low_sid)`.
    let ok_set = unsafe {
        let len = size_of::<TokenMandatoryLabel>() as Dword + GetLengthSid(low_sid);
        let res = SetTokenInformation(
            restricted.0,
            TOKEN_INTEGRITY_LEVEL,
            (&tml as *const TokenMandatoryLabel).cast(),
            len,
        );
        LocalFree(low_sid);
        res
    };
    if ok_set == 0 {
        return Err(last_err("SetTokenInformation(TokenIntegrityLevel)"));
    }

    Ok(restricted)
}

fn quote_win_arg(arg: &str) -> String {
    if !arg.is_empty() && !arg.bytes().any(|b| matches!(b, b' ' | b'\t' | b'"')) {
        return arg.to_string();
    }
    let mut out = String::from("\"");
    let mut backslashes = 0usize;
    for ch in arg.chars() {
        if ch == '\\' {
            backslashes += 1;
        } else if ch == '"' {
            out.push_str(&"\\".repeat(backslashes * 2 + 1));
            out.push('"');
            backslashes = 0;
        } else {
            out.push_str(&"\\".repeat(backslashes));
            backslashes = 0;
            out.push(ch);
        }
    }
    out.push_str(&"\\".repeat(backslashes * 2));
    out.push('"');
    out
}

fn create_inheritable_pipe() -> Result<(OwnedHandle, OwnedHandle), SandboxError> {
    let sa = SecurityAttributes {
        n_length: size_of::<SecurityAttributes>() as Dword,
        lp_security_descriptor: null_mut(),
        b_inherit_handle: 1,
    };
    let mut read_h: Handle = null_mut();
    let mut write_h: Handle = null_mut();
    // SAFETY: Creates an anonymous pipe with inheritable handles, then marks read end non-inheritable.
    let ok = unsafe { CreatePipe(&mut read_h, &mut write_h, &sa, 0) };
    if ok == 0 {
        return Err(last_err("CreatePipe"));
    }
    let read_h = OwnedHandle(read_h);
    let write_h = OwnedHandle(write_h);
    // SAFETY: Prevents child from inheriting the parent's read end of the pipe.
    let ok_flag = unsafe { SetHandleInformation(read_h.0, HANDLE_FLAG_INHERIT, 0) };
    if ok_flag == 0 {
        return Err(last_err("SetHandleInformation"));
    }
    Ok((read_h, write_h))
}

pub fn run_restricted_process(
    executable: &Path,
    args: &[&str],
    cwd: &Path,
    limits: SandboxLimits,
) -> Result<Output, SandboxError> {
    let job = WinJob::create(limits)?;
    let token = create_low_integrity_restricted_token()?;

    let (out_read, out_write) = create_inheritable_pipe()?;
    let (err_read, err_write) = create_inheritable_pipe()?;

    let mut cmd_str = quote_win_arg(&executable.to_string_lossy());
    for arg in args {
        cmd_str.push(' ');
        cmd_str.push_str(&quote_win_arg(arg));
    }
    let mut cmd_wide = to_wide(OsStr::new(&cmd_str));
    let app_wide = to_wide(executable.as_os_str());
    let cwd_wide = to_wide(cwd.as_os_str());

    // SAFETY: Zero-initialized POD structs matching Win32 ABI.
    let mut si: StartupInfoW = unsafe { zeroed() };
    si.cb = size_of::<StartupInfoW>() as Dword;
    si.dw_flags = STARTF_USESTDHANDLES;
    si.h_std_input = null_mut();
    si.h_std_output = out_write.0;
    si.h_std_error = err_write.0;

    let mut pi: ProcessInformation = unsafe { zeroed() };

    // SAFETY: Spawns suspended child process under Low Integrity Restricted Token.
    let ok = unsafe {
        CreateProcessAsUserW(
            token.0,
            app_wide.as_ptr(),
            cmd_wide.as_mut_ptr(),
            null(),
            null(),
            1,
            CREATE_SUSPENDED | CREATE_NO_WINDOW,
            null(),
            cwd_wide.as_ptr(),
            &si,
            &mut pi,
        )
    };
    if ok == 0 {
        return Err(last_err("CreateProcessAsUserW"));
    }
    let proc_h = OwnedHandle(pi.h_process);
    let thread_h = OwnedHandle(pi.h_thread);

    // Close parent's write ends immediately so reading EOF works once child exits.
    drop(out_write);
    drop(err_write);

    // Assign to Job Object BEFORE resuming the primary thread so the child
    // executes every instruction under Job limits.
    if let Err(e) = job.assign_handle(proc_h.0) {
        // SAFETY: Terminate suspended child on assignment failure.
        unsafe {
            TerminateProcess(proc_h.0, 1);
        }
        return Err(e);
    }

    // SAFETY: Resumes the primary thread of the sandboxed process.
    if unsafe { ResumeThread(thread_h.0) } == u32::MAX {
        return Err(last_err("ResumeThread"));
    }

    // Drain stdout/stderr on helper threads while waiting with timeout.
    let out_raw = out_read.0;
    let err_raw = err_read.0;
    std::mem::forget(out_read);
    std::mem::forget(err_read);

    // SAFETY: Ownership of valid pipe read handles transferred to File.
    let mut out_file = unsafe { std::fs::File::from_raw_handle(out_raw.cast()) };
    let mut err_file = unsafe { std::fs::File::from_raw_handle(err_raw.cast()) };

    let out_t = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = out_file.read_to_end(&mut buf);
        buf
    });
    let err_t = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = err_file.read_to_end(&mut buf);
        buf
    });

    let wait_ms = limits.timeout.as_millis().min(u32::MAX as u128) as Dword;
    // SAFETY: Waits for child process up to `wait_ms`.
    let wait_res = unsafe { WaitForSingleObject(proc_h.0, wait_ms) };
    if wait_res == WAIT_TIMEOUT {
        // SAFETY: Kills timed-out process.
        unsafe {
            TerminateProcess(proc_h.0, 124);
            WaitForSingleObject(proc_h.0, 2000);
        }
    }

    let mut exit_code: Dword = 1;
    // SAFETY: Retrieves exit code of terminated process.
    unsafe {
        GetExitCodeProcess(proc_h.0, &mut exit_code);
    }

    let stdout = out_t.join().unwrap_or_default();
    let stderr = err_t.join().unwrap_or_default();

    Ok(Output {
        status: ExitStatus::from_raw(exit_code),
        stdout,
        stderr,
    })
}
