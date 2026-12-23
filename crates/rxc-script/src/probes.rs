// SPDX-License-Identifier: MIT
//! The P0-6 API probes (`reference/tools/probes.tcl`) run against Rxcircuit exactly as
//! `reference/tools/run_probe.tcl` runs them against the C XCircuit: one fresh engine and
//! interpreter per command, the fixture loaded, the same helper procs and normalization.
//! Used by the `api_probes` test and by `rxcircuit reference` (writes `api/<cmd>.tsv`).

use crate::Script;
use rxc_engine::{Engine, Env};

/// Helper procs and the probe loop (as run_probe.tcl).
pub const RUNNER: &str = r#"
proc mkpoly {}  { xcircuit::polygon make 2 {-500 -500} {-400 -500} }
proc mklabel {} { xcircuit::label make normal {{Text "lbl"}} {-500 -600} }
proc mkinst {}  { xcircuit::instance make analog::capacitor {-500 -700} }
proc nparts {}  { xcircuit::deselect; llength [xcircuit::object parts] }
proc sel {h}    { xcircuit::deselect; xcircuit::select $h }
namespace eval ::rxcprobe {}
proc ::rxcprobe::normalize {s} {
    set s [string map [list $::rxcprobe::work <WORK>] $s]
    set map {}
    set n 0
    foreach h [regexp -all -inline {\mH[0-9A-Fa-f]{6,}\M} $s] {
        if {![dict exists $map $h]} { dict set map $h "<h[incr n]>" }
    }
    return [string map $map $s]
}
proc ::rxcprobe::run {plist} {
    set out {}
    for {set i 0} {$i < [llength $plist]} {incr i} {
        lassign [lindex $plist $i] id script
        if {[string match skip:* $id]} {
            lappend out "$i\t$id\tskip\t$script"; continue
        }
        catch {xcircuit::page 1 goto}
        catch {xcircuit::deselect}
        set rc [catch {uplevel #0 $script} res]
        set res [string map {"\n" " | " "\t" " "} [normalize $res]]
        lappend out "$i\t$id\t[expr {$rc ? "error" : "ok"}]\t$res"
    }
    return $out
}
"#;

/// Run the probes of command `cmd` (from the probe file `probes`) on a fresh session with
/// `fixture` loaded; `work` is the working directory masked as `<WORK>`. Returns the
/// result lines (`index\tid\tok|error|skip\tresult`). Needs a large native stack (the
/// callers run it on a thread with 512 MiB).
pub fn run_command(
    env: Env,
    cmd: &str,
    work: &str,
    fixture: &str,
    probes: &str,
) -> Result<Vec<String>, String> {
    let mut s = Script::new(Engine::new(env));
    s.interp.set_stack_budget(200 << 20);
    s.eval("set ::batch_mode true").map_err(|e| e.message())?;
    s.interp
        .set_var("::fixture", fixture)
        .map_err(|e| e.message())?;
    s.eval(RUNNER).map_err(|e| e.message())?;
    s.interp
        .set_var("::rxcprobe::work", work)
        .map_err(|e| e.message())?;
    s.interp
        .set_var("::probefile", probes)
        .map_err(|e| e.message())?;
    s.eval("source $::probefile").map_err(|e| e.message())?;
    s.eval("xcircuit::page load $::fixture")
        .map_err(|e| format!("load: {}", e.message()))?;
    s.interp.set_var("::cmd", cmd).map_err(|e| e.message())?;
    let out = s
        .eval("::rxcprobe::run [dict get $probes $::cmd]")
        .map_err(|e| e.message())?;
    rxc_tcl::parse_list(&out).map_err(|e| e.message())
}
