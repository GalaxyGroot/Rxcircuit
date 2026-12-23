# run_probe.tcl - run the probes of one xcircuit:: command (tools/probes.tcl).
#   xcircdnull run_probe.tcl list                                 print the command names
#   xcircdnull run_probe.tcl <lib-dir> <fixture.ps> <command> <first-index> <out-dir>
# Appends "index<TAB>id<TAB>ok|error|skip<TAB>result" lines to <out-dir>/<command>.tsv.
# Before each probe, writes "index<TAB>id" to <out-dir>/.<command>.cur, so a crash can be
# attributed and the runner (run_probes.sh) can restart after it.
# Results are normalized: element handles become <h1>, <h2>, ... in order of appearance
# within each result; the work directory becomes <WORK>.
set here [file dirname [file normalize [info script]]]
source [file join $here probes.tcl]
if {[lindex $argv 0] eq "list"} { puts [dict keys $probes]; exit 0 }
lassign $argv libdir fixture cmd first outdir
set fixture [file normalize $fixture]
set outdir [file normalize $outdir]
set plist [dict get $probes $cmd]
if {$first >= [llength $plist]} { exit 0 }
file mkdir $outdir
set work [file join $outdir .work_$cmd]
file mkdir $work

set ::batch_mode true
set ::env(XCIRCUIT_LIB_DIR) $libdir
set ::env(XCIRCUIT_SRC_DIR) $libdir
set ::env(HOME) $work
set ::argv {-nowrapper}
set ::argc 1
source [file join $libdir xcircuit.tcl]
cd $work
file copy -force $fixture [file join $work fixture.ps]
xcircuit::page load [file join $work fixture.ps]

proc mkpoly {}  { xcircuit::polygon make 2 {-500 -500} {-400 -500} }
proc mklabel {} { xcircuit::label make normal {{Text "lbl"}} {-500 -600} }
proc mkinst {}  { xcircuit::instance make analog::capacitor {-500 -700} }
# deselect first: with a selection, "object parts" lists only the selected instances
proc nparts {}  { xcircuit::deselect; llength [xcircuit::object parts] }
proc sel {h}    { xcircuit::deselect; xcircuit::select $h }

# Runner state lives in the ::rxcprobe namespace and the loop runs inside a proc: probes
# run at global level and may set any global (h, i, n, r ...) without disturbing it.
namespace eval ::rxcprobe {}
set ::rxcprobe::work $work
proc ::rxcprobe::normalize {s} {
    set s [string map [list $::rxcprobe::work <WORK>] $s]
    set map {}
    set n 0
    foreach h [regexp -all -inline {\mH[0-9A-Fa-f]{6,}\M} $s] {
        if {![dict exists $map $h]} { dict set map $h "<h[incr n]>" }
    }
    return [string map $map $s]
}

proc ::rxcprobe::run {plist first cmd outdir} {
    set out [open [file join $outdir $cmd.tsv] a]
    fconfigure $out -translation lf -encoding utf-8
    for {set i $first} {$i < [llength $plist]} {incr i} {
        lassign [lindex $plist $i] id script
        set cur [open [file join $outdir .$cmd.cur] w]; puts $cur "$i\t$id"; close $cur
        if {[string match skip:* $id]} {
            puts $out "$i\t$id\tskip\t$script"; flush $out; continue
        }
        # Same starting point for every probe: page 1, nothing selected.
        catch {xcircuit::page 1 goto}
        catch {xcircuit::deselect}
        set rc [catch {uplevel #0 $script} res]
        set res [string map {"\n" " | " "\t" " "} [normalize $res]]
        puts $out "$i\t$id\t[expr {$rc ? "error" : "ok"}]\t$res"
        flush $out
    }
    close $out
    file delete [file join $outdir .$cmd.cur]
}

::rxcprobe::run $plist $first $cmd $outdir
exit 0
