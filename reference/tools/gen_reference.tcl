# gen_reference.tcl - produce the reference outputs of the C XCircuit for one input file.
#
#   xcircdnull gen_reference.tcl <xcircuit-lib-dir> <input.ps|input.lps> <out-dir>
#   (or: tclsh8.6 gen_reference.tcl ...  -- same thing, the script sets batch_mode itself)
#
# <xcircuit-lib-dir> is an installed/packaged XCircuit: xcircuit.so plus the build_win32
# runtime scripts (what scripts/build_linux.sh produces). Runs without a display: no Tk,
# XCircuit draws into a Cairo image surface (tclxcircuit.c, "assuming batch mode").
#
# Writes into <out-dir>:
#   steps.tsv           one line per step: step <TAB> ok|error <TAB> message (single line)
#   roundtrip.ps        page 1 saved again                       (drawings)
#   page.svg            SVG export of page 1                     (drawings)
#   <name>.spice ...    netlists: spice, spiceflat, sim, simflat, pcb (named after the schematic)
#   info.txt            page/library facts (name, filename, bbox, size, object lists)
# The caller captures stdout/stderr (XCircuit's messages) into log.txt.
#
# Every step is caught: a failing step is a reference result too (Rxcircuit must fail the
# same way or better), so the script always runs to the end and exits 0 unless it cannot
# start XCircuit at all (exit 2).

if {[llength $argv] != 3} {
    puts stderr "usage: gen_reference.tcl <xcircuit-lib-dir> <input> <out-dir>"
    exit 2
}
lassign $argv libdir input outdir
set libdir [file normalize $libdir]
set input  [file normalize $input]
set outdir [file normalize $outdir]
file mkdir $outdir
# Work on a copy inside the output tree, so paths XCircuit records (page filename, %%Title)
# are under <out-dir>, which refcheck.py masks; the corpus location then doesn't matter.
file mkdir [file join $outdir .input]
file copy -force $input [file join $outdir .input [file tail $input]]
set input [file join $outdir .input [file tail $input]]

set steps [open [file join $outdir steps.tsv] w]
fconfigure $steps -translation lf -encoding utf-8
proc step {name script} {
    global steps
    set rc [catch {uplevel #0 $script} res]
    set msg [string map {"\n" " | " "\t" " "} $res]
    puts $steps "$name\t[expr {$rc ? "error" : "ok"}]\t$msg"
    flush $steps
    return [expr {$rc == 0}]
}

# --- start XCircuit in batch mode ----------------------------------------------------
set ::batch_mode true
set ::env(XCIRCUIT_LIB_DIR) $libdir
set ::env(XCIRCUIT_SRC_DIR) $libdir
# Keep the user's ~/.xcircuitrc and recovery files out of the reference.
set ::env(HOME) [file join $outdir .home]
file mkdir $::env(HOME)
set ::argv {-nowrapper}
set ::argc 1
if {[catch {uplevel #0 [list source [file join $libdir xcircuit.tcl]]} err]} {
    puts $steps "start\terror\t[string map {"\n" " | "} $err]"
    close $steps
    puts stderr "cannot start XCircuit: $err"
    exit 2
}
puts $steps "start\tok\t[package provide Xcircuit]"

# Netlists are written to the current directory as <schematic name>.<extension>.
cd $outdir

set info [open [file join $outdir info.txt] w]
fconfigure $info -translation lf -encoding utf-8
proc fact {key script} {
    global info
    if {[catch {uplevel #0 $script} res]} { set res "ERROR: $res" }
    puts $info "$key: [string map {"\n" " | "} $res]"
    flush $info   ;# a later segfault must not lose what was already found
}

set ext [string tolower [file extension $input]]
if {$ext eq ".lps"} {
    # --- library file: load it into a new library page, list what it defines ----------
    # (Not "library directory" without "list": that switches to the directory page and
    # redraws, which segfaults in batch mode -- see reference/README.md.)
    if {[step library_load [list xcircuit::library load $input]]} {
        fact library_list      {xcircuit::library list}
        fact library_directory {xcircuit::library directory list}
        fact technology_list   {xcircuit::technology list}
        # The technology holding the input's objects; save it back (library round trip).
        # 1 exact: its file is our input copy.  2 basename: a library XCircuit already
        # loaded at start-up from its own lib dir (reloading adds nothing; the corpus
        # copies are byte-identical to those files).  3 user: files marked "Library name
        # is: (user)" go into the unnamed user technology.
        set ::rxc_tech ""
        set ::rxc_match none
        if {[catch {xcircuit::technology list} techs]} { set techs {} }
        set files {}
        foreach t $techs {
            if {[catch {xcircuit::technology filename $t} f]} { set f "" }
            lappend files $t $f
        }
        fact technology_files {set files}
        foreach {t f} $files {
            if {$f ne "" && [file rootname [file normalize $f]] eq [file rootname $input]} {
                set ::rxc_tech $t; set ::rxc_match exact
            }
        }
        if {$::rxc_match eq "none"} {
            foreach {t f} $files {
                if {$f ne "" && [file rootname [file tail $f]] eq [file rootname [file tail $input]]} {
                    set ::rxc_tech $t; set ::rxc_match basename
                }
            }
        }
        if {$::rxc_match eq "none" && [lsearch -exact $techs ""] >= 0
                && ![catch {xcircuit::library list} objs] && [llength $objs] > 0} {
            set ::rxc_tech ""; set ::rxc_match user
        }
        fact technology_name  {set ::rxc_tech}
        fact technology_match {set ::rxc_match}
        if {$::rxc_match ne "none"} {
            fact technology_objects [list xcircuit::technology objects $::rxc_tech]
            step save_roundtrip [list xcircuit::technology save $::rxc_tech \
                    [file join $outdir roundtrip.lps]]
        } else {
            step save_roundtrip {error "no technology recorded for the input file"}
        }
    }
} else {
    # --- drawing ---------------------------------------------------------------------
    if {[step page_load [list xcircuit::page load $input]]} {
        fact page_filename {xcircuit::page filename}
        fact page_label    {xcircuit::page label}
        fact page_bbox     {xcircuit::page bbox}
        fact page_size     {xcircuit::page size}
        fact page_scale    {xcircuit::page scale}
        fact page_orientation {xcircuit::page orientation}
        fact page_encapsulation {xcircuit::page encapsulation}
        fact page_links    {xcircuit::page links}
        fact page_list     {xcircuit::page list}

        # Round trip: save under the file's own name, so every page of a multi-page file
        # is written (pages sharing a file name are saved together; "page save <other
        # name>" writes only the current page), then copy it to roundtrip.ps.
        step save_roundtrip {
            set ::rxc_saved [xcircuit::page filename]
            xcircuit::page save
            if {![file exists $::rxc_saved]} { append ::rxc_saved .ps }
            file copy -force $::rxc_saved [file join $::outdir roundtrip.ps]
        }

        # SVG and netlists of every page: a file with several pages (hierarchy, sheets)
        # has a netlist per page, each named after its schematic. Page 1 keeps the plain
        # names (page.svg, netlist_spice ...); later pages add "@<page number>".
        # Note the argument order: "page <number> goto", not "page goto <number>".
        # format, extension, flags (see the "write" case of xctcl_netlist in tclxcircuit.c)
        set ::rxc_pages {1}
        catch {set ::rxc_pages [xcircuit::page list]}
        set first 1
        foreach pg $::rxc_pages {
            set sfx [expr {$first ? "" : "@$pg"}]
            if {!$first} { step goto$sfx [list xcircuit::page $pg goto] }
            step svg$sfx [list xcircuit::svg [file join $outdir page$sfx.svg]]
            foreach {fmt extn flag} {
                spice spice     {}
                spice spiceflat -flat
                sim   sim       {}
                sim   simflat   -flat
                pcb   pcb       {}
            } {
                step netlist_$extn$sfx [concat [list xcircuit::netlist write $fmt $extn] $flag]
            }
            set first 0
        }
    }
}

close $info
close $steps
exit 0
