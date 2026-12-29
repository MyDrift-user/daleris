//! Which Daleris this is: the one from the releases, or the nightly build, which is an app of its own and can be installed
//! beside it. A build is a nightly one when `DALERIS_NIGHTLY` holds its version, as the release workflow sets it. All that
//! has to differ, so that neither takes anything of the other's, comes from here: see also `installer/names.sh` and
//! `installer/windows/names.ps1`, which say the same for the installers.

/// The version of a nightly build.
pub const NIGHTLY: Option<&str> = match option_env!("DALERIS_NIGHTLY") {
    Some(v) if !v.is_empty() => Some(v),
    _ => None,
};

/// The first one in a release, the second in a nightly build. Works in constants too.
#[macro_export]
macro_rules! by_build {
    ($usual:expr, $nightly:expr) => {
        if $crate::app::NIGHTLY.is_some() { $nightly } else { $usual }
    };
}

/// What people see, and what its folders and registry keys are called.
pub const NAME: &str = by_build!("Daleris", "Daleris Nightly");
/// The same for files and for the desktop.
pub const ID: &str = by_build!("daleris", "daleris-nightly");
/// The program's file on Windows.
pub const EXE: &str = by_build!("daleris.exe", "daleris-nightly.exe");
