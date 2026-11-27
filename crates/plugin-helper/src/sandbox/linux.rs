#![allow(unsafe_code)]

use std::io;
use std::path::Path;

use landlock::{ABI, Access, AccessFs, CompatLevel, Compatible, PathBeneath, PathFd, Ruleset, RulesetAttr, RulesetCreatedAttr, RulesetStatus};
use seccompiler::{BpfProgram, SeccompAction, SeccompCmpArgLen, SeccompCmpOp, SeccompCondition, SeccompFilter, SeccompRule};

pub(crate) fn apply(bundle: &Path, data: &Path, parent: i32) -> Result<Option<String>, String> {
    // SAFETY: these are unowned inherited descriptors above the three stdio descriptors set by the launcher.
    if unsafe { libc::syscall(libc::SYS_close_range, 3u32, u32::MAX, 0u32) } != 0 {
        return Err(format!("closing inherited helper descriptors: {}", io::Error::last_os_error()));
    }
    // SAFETY: this is a new single-threaded helper; the prctl arguments are Linux's scalar parent-death settings.
    if unsafe { libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL, 0, 0, 0) } != 0 {
        return Err(format!("setting the helper parent-death signal: {}", io::Error::last_os_error()));
    }
    // SAFETY: getppid takes no arguments and detects a parent exit racing with prctl.
    if unsafe { libc::getppid() } != parent {
        return Err("the helper's parent has exited".into());
    }
    // SAFETY: no threads or plugin code exist at this point. The flags create private user and network namespaces.
    let warning = (unsafe { libc::unshare(libc::CLONE_NEWUSER | libc::CLONE_NEWNET) } != 0)
        .then(|| format!("the helper could not create a network namespace: {}; socket creation is disabled by seccomp", io::Error::last_os_error()));
    restrict_files(bundle, data).map_err(|error| format!("applying the helper's filesystem sandbox: {error}"))?;
    restrict_syscalls().map_err(|error| format!("applying the helper's syscall filter: {error}"))?;
    Ok(warning)
}

fn restrict_files(bundle: &Path, data: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let abi = ABI::V3;
    let read = AccessFs::from_read(abi);
    let mut rules = Ruleset::default()
        .set_compatibility(CompatLevel::HardRequirement)
        .handle_access(AccessFs::from_all(abi))?
        .create()?
        .add_rule(PathBeneath::new(PathFd::new(bundle)?, read))?
        .add_rule(PathBeneath::new(
            PathFd::new(data)?,
            AccessFs::from_all(abi) & !(AccessFs::Execute | AccessFs::MakeBlock | AccessFs::MakeChar | AccessFs::MakeFifo | AccessFs::MakeSock),
        ))?;
    for dir in ["/lib", "/lib64", "/usr/lib", "/usr/lib64"] {
        if Path::new(dir).is_dir() {
            rules = rules.add_rule(PathBeneath::new(PathFd::new(dir)?, read))?;
        }
    }
    if Path::new("/etc/ld.so.cache").is_file() {
        rules = rules.add_rule(PathBeneath::new(PathFd::new("/etc/ld.so.cache")?, AccessFs::ReadFile))?;
    }
    if rules.restrict_self()?.ruleset != RulesetStatus::FullyEnforced {
        return Err("Landlock could not enforce the filesystem rules".into());
    }
    Ok(())
}

fn restrict_syscalls() -> Result<(), Box<dyn std::error::Error>> {
    let denied = [
        libc::SYS_socket,
        libc::SYS_socketpair,
        libc::SYS_io_uring_setup,
        libc::SYS_execve,
        libc::SYS_execveat,
        libc::SYS_unshare,
        libc::SYS_setns,
        libc::SYS_ptrace,
        libc::SYS_process_vm_readv,
        libc::SYS_process_vm_writev,
        libc::SYS_pidfd_getfd,
        libc::SYS_pidfd_send_signal,
        libc::SYS_kill,
        libc::SYS_tkill,
        libc::SYS_rt_sigqueueinfo,
        libc::SYS_rt_tgsigqueueinfo,
        libc::SYS_mount,
        libc::SYS_bpf,
        libc::SYS_perf_event_open,
        libc::SYS_keyctl,
        libc::SYS_add_key,
        libc::SYS_request_key,
        libc::SYS_userfaultfd,
        libc::SYS_chroot,
        libc::SYS_fchmod,
        libc::SYS_fchmodat,
        libc::SYS_fchmodat2,
        libc::SYS_fchown,
        libc::SYS_fchownat,
        libc::SYS_utimensat,
        libc::SYS_setxattr,
        libc::SYS_lsetxattr,
        libc::SYS_fsetxattr,
        libc::SYS_removexattr,
        libc::SYS_lremovexattr,
        libc::SYS_fremovexattr,
        #[cfg(target_arch = "x86_64")]
        libc::SYS_fork,
        #[cfg(target_arch = "x86_64")]
        libc::SYS_vfork,
        #[cfg(target_arch = "x86_64")]
        libc::SYS_chmod,
        #[cfg(target_arch = "x86_64")]
        libc::SYS_chown,
        #[cfg(target_arch = "x86_64")]
        libc::SYS_lchown,
        #[cfg(target_arch = "x86_64")]
        libc::SYS_utime,
        #[cfg(target_arch = "x86_64")]
        libc::SYS_utimes,
        #[cfg(target_arch = "x86_64")]
        libc::SYS_futimesat,
    ];
    let mut rules: std::collections::BTreeMap<_, _> = denied.into_iter().map(|syscall| (syscall, vec![])).collect();
    let thread = libc::CLONE_THREAD as u64;
    rules.insert(
        libc::SYS_clone,
        vec![SeccompRule::new(vec![SeccompCondition::new(0, SeccompCmpArgLen::Qword, SeccompCmpOp::MaskedEq(thread), 0)?])?],
    );
    rules.insert(
        libc::SYS_prctl,
        vec![SeccompRule::new(vec![SeccompCondition::new(0, SeccompCmpArgLen::Dword, SeccompCmpOp::Eq, libc::PR_SET_PDEATHSIG as u64)?])?],
    );
    rules.insert(
        libc::SYS_tgkill,
        vec![SeccompRule::new(vec![SeccompCondition::new(0, SeccompCmpArgLen::Dword, SeccompCmpOp::Ne, u64::from(std::process::id()))?])?],
    );
    let arch = std::env::consts::ARCH.try_into()?;
    let no_processes: BpfProgram = SeccompFilter::new(rules, SeccompAction::Allow, SeccompAction::Errno(libc::EPERM as u32), arch)?.try_into()?;
    let legacy_clone: BpfProgram =
        SeccompFilter::new([(libc::SYS_clone3, vec![])].into(), SeccompAction::Allow, SeccompAction::Errno(libc::ENOSYS as u32), arch)?.try_into()?;
    seccompiler::apply_filter(&legacy_clone)?;
    seccompiler::apply_filter(&no_processes)?;
    Ok(())
}
