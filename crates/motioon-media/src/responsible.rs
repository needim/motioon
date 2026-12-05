//! macOS privacy permissions (such as speech recognition) are granted to the "responsible app".
//! If an unbundled binary is launched from Terminal or another app, that app becomes
//! responsible; if its Info.plist has no usage description, the system kills the process.
//! So when running outside a bundle, the process relaunches itself as "self-responsible".

use std::ffi::{CString, c_int};

const ENV: &str = "MOTIOON_RESPONSIBLE";

unsafe extern "C" {
    // In libsystem; Chromium, Zed etc. use it for the same purpose.
    fn responsibility_spawnattrs_setdisclaim(
        attr: *mut libc::posix_spawnattr_t,
        disclaim: c_int,
    ) -> c_int;
}

/// Relaunches the process as self-responsible if needed and exits with the child's exit code.
/// Does nothing inside an .app bundle or if already relaunched.
/// Must be called at the very start of `main`, before any threads are spawned.
pub fn become_responsible_process() {
    if std::env::var_os(ENV).is_some() {
        return;
    }
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    if exe.to_string_lossy().contains(".app/Contents/MacOS/") {
        return;
    }
    let Ok(path) = CString::new(exe.as_os_str().as_encoded_bytes()) else {
        return;
    };
    let args: Vec<CString> = std::env::args_os()
        .filter_map(|a| CString::new(a.as_encoded_bytes()).ok())
        .collect();
    let mut env: Vec<CString> = std::env::vars_os()
        .filter_map(|(k, v)| {
            let mut kv = k.as_encoded_bytes().to_vec();
            kv.push(b'=');
            kv.extend_from_slice(v.as_encoded_bytes());
            CString::new(kv).ok()
        })
        .collect();
    env.push(CString::new(format!("{ENV}=1")).expect("valid"));
    let argv: Vec<*mut libc::c_char> = args
        .iter()
        .map(|a| a.as_ptr() as *mut _)
        .chain([std::ptr::null_mut()])
        .collect();
    let envp: Vec<*mut libc::c_char> = env
        .iter()
        .map(|e| e.as_ptr() as *mut _)
        .chain([std::ptr::null_mut()])
        .collect();

    unsafe {
        let mut attr: libc::posix_spawnattr_t = std::ptr::null_mut();
        if libc::posix_spawnattr_init(&mut attr) != 0 {
            return;
        }
        if responsibility_spawnattrs_setdisclaim(&mut attr, 1) != 0 {
            libc::posix_spawnattr_destroy(&mut attr);
            return;
        }
        let mut pid: libc::pid_t = 0;
        let rc = libc::posix_spawn(
            &mut pid,
            path.as_ptr(),
            std::ptr::null(),
            &attr,
            argv.as_ptr(),
            envp.as_ptr(),
        );
        libc::posix_spawnattr_destroy(&mut attr);
        if rc != 0 {
            return; // could not relaunch: continue as is
        }
        // Ctrl+C also goes to the child; the parent waits for it to finish.
        libc::signal(libc::SIGINT, libc::SIG_IGN);
        let mut status: c_int = 0;
        while libc::waitpid(pid, &mut status, 0) < 0 {
            if *libc::__error() != libc::EINTR {
                std::process::exit(1);
            }
        }
        let code = if libc::WIFEXITED(status) {
            libc::WEXITSTATUS(status)
        } else {
            128 + libc::WTERMSIG(status)
        };
        std::process::exit(code);
    }
}
