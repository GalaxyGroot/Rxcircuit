# gen_scripts.tcl - reference outputs of XCircuit's non-GUI Tcl scripts (P6-3 oracle).
#
#   xcircdnull gen_scripts.tcl <xcircuit-lib-dir> <case> <out-dir>
#   rxcircuit run gen_scripts.tcl <xcircuit-lib-dir> <case> <out-dir>     (the Rust port)
#   cases: sinusoid keybindings xcircuitrc_music pcbout
#
# One XCircuit process per case (run_scripts.sh). Writes <out-dir>/steps.tsv (step, ok|error,
# result) and the files a case produces. Every step is caught.
if {[llength $argv] != 3} { puts stderr "usage: gen_scripts.tcl <lib-dir> <case> <out-dir>"; exit 2 }
lassign $argv libdir case outdir
set libdir [file normalize $libdir]
set outdir [file normalize $outdir]
set here [file dirname [file normalize [info script]]]
set corpus [file normalize [file join $here .. corpus]]
file mkdir $outdir
set steps [open [file join $outdir steps.tsv] w]
fconfigure $steps -translation lf -encoding utf-8
proc step {name script} {
    global steps
    set rc [catch {uplevel #0 $script} res]
    puts $steps "$name\t[expr {$rc ? "error" : "ok"}]\t[string map {"\n" " | " "\t" " "} $res]"
    flush $steps
    return [expr {$rc == 0}]
}
set ::batch_mode true
set ::env(XCIRCUIT_LIB_DIR) $libdir
set ::env(XCIRCUIT_SRC_DIR) $libdir
set ::env(HOME) [file join $outdir .home]
file mkdir $::env(HOME)
set ::argv {-nowrapper}
set ::argc 1
if {[catch {uplevel #0 [list source [file join $libdir xcircuit.tcl]]} err]} {
    puts $steps "start\terror\t[string map {"\n" " | "} $err]"; close $steps; exit 2
}
puts $steps "start\tok\t[package provide Xcircuit]"
cd $outdir

switch -- $case {
    sinusoid {
        step source [list source [file join $libdir sinusoid.tcl]]
        step draw {xcircuit::page filename [file join $::outdir sinusoid.ps]; sinusoid 100 200 1.0; llength [xcircuit::object parts]}
        step save {xcircuit::page save; file exists [file join $::outdir sinusoid.ps]}
    }
    keybindings {
        # keybindings_default.tcl is sourced at start-up; list what it bound
        foreach k {r R o O x X d D c C e E "Control_l" "Return" "space"} {
            step "key:$k" [list xcircuit::bindkey $k]
        }
        foreach f {Rotate Delete Copy Edit Redraw "Zoom In" "Zoom Out" Pan "Text Return"} {
            step "func:$f" [list xcircuit::bindkey -func $f]
        }
    }
    xcircuitrc_music {
        step source [list source [file join $corpus scripts xcircuitrc_music.tcl]]
        step library_dir {xcircuit::library directory list}
        step library_list {xcircuit::library list}
        step boxedit {xcircuit::config boxedit}
        step colorscheme {xcircuit::config colorscheme}
        step label_family {xcircuit::label family}
        step key_backspace {xcircuit::bindkey BackSpace}
    }
    pcbout {
        step load [list xcircuit::page load [file join $corpus examples analog1.ps]]
        step source [list source [file join $libdir pcbout.tcl]]
        step convert {xcirc_to_pcb [file join $::outdir analog1.pcbout]}
        step exists {file exists [file join $::outdir analog1.pcbout]}
    }
    default { step unknown_case {error "unknown case $case"} }
}
close $steps
exit 0
