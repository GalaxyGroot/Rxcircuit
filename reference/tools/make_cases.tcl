# make_cases.tcl - build the P0-5 coverage drawings with the C XCircuit, one case per run.
#
#   xcircdnull make_cases.tcl <xcircuit-lib-dir> <case> <out-dir>
#   cases: elements text params globals hier bus multipage pagesetup   (or "list")
#
# Writes <out-dir>/case_<case>.ps and <out-dir>/case_<case>.steps.tsv (one line per
# operation: name, ok|error, result). Every operation is caught, so one wrong call doesn't
# stop the case; the steps file shows what to fix. After review the .ps files become
# permanent corpus files (corpus/cases/, see reference/README.md); this script only runs
# again to add or change cases.
#
# Coordinates are XCircuit internal units (y up). Wires connect only where end points meet
# exactly, so every junction below is a shared end point.

set cases {elements text params globals hier bus multipage pagesetup}
if {[llength $argv] == 1 && [lindex $argv 0] eq "list"} { puts $cases; exit 0 }
if {[llength $argv] != 3} {
    puts stderr "usage: make_cases.tcl <xcircuit-lib-dir> <case> <out-dir>   (cases: $cases)"
    exit 2
}
lassign $argv libdir case outdir
if {$case ni $cases} { puts stderr "unknown case $case (cases: $cases)"; exit 2 }
set libdir [file normalize $libdir]
set outdir [file normalize $outdir]
file mkdir $outdir
set steps [open [file join $outdir case_$case.steps.tsv] w]
fconfigure $steps -translation lf -encoding utf-8

# op name script: run, log, return the result ("" on error); ::last_ok tells success.
# Deselects first: commands given a handle (parameter set, label anchor) leave it
# selected, and "make" commands refuse to run with a selection.
proc op {name script} {
    global steps
    catch {xcircuit::deselect}
    set rc [catch {uplevel 1 $script} res]
    set ::last_ok [expr {!$rc}]
    puts $steps "$name\t[expr {$rc ? "error" : "ok"}]\t[string map {"\n" " | " "\t" " "} $res]"
    flush $steps
    if {$rc} { return "" }
    return $res
}
proc wire {name args} {
    op $name [list xcircuit::polygon make [llength $args] {*}$args]
}
# Apply a style command to one element: select it, run, deselect.
proc styled {name h script} {
    if {$h eq ""} { op $name {error "no element (creation failed)"}; return }
    op $name "xcircuit::select [list $h]; $script; xcircuit::deselect"
}

# --- start XCircuit in batch mode (as gen_reference.tcl) ---------------------------------
set ::batch_mode true
set ::env(XCIRCUIT_LIB_DIR) $libdir
set ::env(XCIRCUIT_SRC_DIR) $libdir
set ::env(HOME) [file join $outdir .home]
file mkdir $::env(HOME)
set ::argv {-nowrapper}
set ::argc 1
if {[catch {uplevel #0 [list source [file join $libdir xcircuit.tcl]]} err]} {
    puts $steps "start\terror\t[string map {"\n" " | "} $err]"
    close $steps
    exit 2
}
puts $steps "start\tok\t[package provide Xcircuit]"
cd $outdir

# --- cases ---------------------------------------------------------------------------
switch -- $case {
  elements {
    # Every element type, border and fill style, colors, instance transforms.
    op page_label {xcircuit::page label elements}
    set p1 [op polygon_open   {xcircuit::polygon make 3 {-400 300} {-300 400} {-200 300}}]
    set p2 [op polygon_box    {xcircuit::polygon make box {-400 0} {-200 200}}]
    set p3 [op polygon_closed {xcircuit::polygon make 4 {-150 0} {-50 200} {50 200} {-50 0}}]
    styled border_dashed $p1 {xcircuit::border dashed}
    styled border_dotted $p2 {xcircuit::border dotted}
    styled border_closed $p3 {xcircuit::border closed}
    styled fill_solid    $p2 {xcircuit::fill solid}
    styled fill_50       $p3 {xcircuit::fill 50}
    styled fill_opaque   $p3 {xcircuit::fill opaque}
    set a1 [op arc_circle  {xcircuit::arc make {200 100} 80}]
    set a2 [op arc_ellipse {xcircuit::arc make {400 100} 80 40 0 360}]
    set a3 [op arc_partial {xcircuit::arc make {600 100} 80 30 240}]
    styled arc_fill $a1 {xcircuit::fill 25}
    set s1 [op spline {xcircuit::spline make {-400 -200} {-300 -100} {-200 -300} {-100 -200}}]
    set pa [op path_parts1 {xcircuit::polygon make 2 {0 -200} {100 -200}}]
    set pb [op path_parts2 {xcircuit::spline make {100 -200} {150 -100} {200 -300} {250 -200}}]
    op path_join [list xcircuit::path make [list $pa $pb]]
    # Batch mode has no X display, so color names don't resolve (query_named_color);
    # add RGB entries and use their table index.
    set red  [op color_add_red  {xcircuit::color add #ff0000}]
    set blue [op color_add_blue {xcircuit::color add #0000ff}]
    styled color_red  $s1 [list xcircuit::color set $red]
    styled color_blue $a2 [list xcircuit::color set $blue]
    styled linewidth  $p1 {xcircuit::border set 3}
    set i1 [op inst_plain   {xcircuit::instance make analog::capacitor {-300 -500}}]
    set i2 [op inst_rotated {xcircuit::instance make analog::capacitor {-100 -500}}]
    set i3 [op inst_flipped {xcircuit::instance make analog::capacitor {100 -500}}]
    set i4 [op inst_scaled  {xcircuit::instance make analog::capacitor {300 -500}}]
    if {$i2 ne ""} { op rotate_90   [list xcircuit::element $i2 rotate 90] }
    if {$i3 ne ""} { op flip_h      [list xcircuit::element $i3 flip horizontal] }
    if {$i4 ne ""} { op scale_1_5   [list xcircuit::instance $i4 scale 1.5] }
    op element_count {llength [xcircuit::object parts]}
  }
  text {
    # Label formatting, fonts, encodings, anchoring.
    op page_label {xcircuit::page label text}
    op plain     {xcircuit::label make normal {{Text "Plain text"}} {0 600}}
    op subsup    {xcircuit::label make normal {{Text "V"} {Subscript} {Text "out"} {Normalscript} {Text " x"} {Superscript} {Text "2"} {Normalscript}} {0 500}}
    op overline  {xcircuit::label make normal {{Overline} {Text "RESET"} {{No Line}} {Text " and "} {Underline} {Text "under"} {{No Line}}} {0 400}}
    set y 300
    foreach f {Times-Roman Helvetica-Bold Courier-Italic Helvetica-Oblique Times-BoldItalic} {
        op loadfont_$f [list xcircuit::loadfont $f]
        op font_$f [list xcircuit::label make normal [list [list Font $f] [list Text "$f "]] [list 800 $y]]
        incr y -80
    }
    op symbol    {xcircuit::label make normal {{Font Symbol} {Text "abgdW"}} {0 200}}
    op latin1    {xcircuit::label make normal {{Text "Résistance 10 µA at 25 °C"}} {0 100}}
    op scaled    {xcircuit::label make normal {{{Font Scale} 2.0} {Text "Big"}} {0 0}}
    op multiline {xcircuit::label make normal {{Text "line one"} {Return} {Text "line two"}} {0 -150}}
    op spaces    {xcircuit::label make normal {{Text "a"} {{Half Space}} {Text "b"} {{Quarter Space}} {Text "c"}} {0 -300}}
    set l1 [op anchor_label {xcircuit::label make normal {{Text "right/top"}} {600 0}}]
    if {$l1 ne ""} {
        op anchor_right [list xcircuit::label $l1 anchor right]
        op anchor_top   [list xcircuit::label $l1 anchor top]
        op font_by_handle [list xcircuit::label $l1 font Helvetica-Bold]
    }
    set l2 [op justify_label {xcircuit::label make normal {{Text "centered"} {Return} {Text "two lines"}} {600 -200}}]
    if {$l2 ne ""} { op justify_center [list xcircuit::label $l2 justify center] }
    op element_count {llength [xcircuit::object parts]}
  }
  params {
    # Parameterized library parts: defaults and per-instance values.
    op page_label {xcircuit::page label params}
    set r1 [op res_default {xcircuit::instance make analoglib3::Resistor {0 0}}]
    set r2 [op res_custom  {xcircuit::instance make analoglib3::Resistor {200 0}}]
    set r3 [op res_custom2 {xcircuit::instance make analoglib3::Resistor {400 0}}]
    # "instance make" copies the library page's instance, which analoglib3 shows rotated
    # 90 degrees; turn them upright so the pins sit at {x, +-64} where the wires end.
    # (270 either way gives 0 or 180 degrees; both put the pins on the same points.)
    foreach h [list $r1 $r2 $r3] n {1 2 3} {
        if {$h ne ""} { op upright_r$n [list xcircuit::element $h rotate 270] }
    }
    foreach {h key val} [list $r2 value 4.7 $r2 units k $r3 value 220 $r3 units {}] {
        if {$h eq ""} continue
        op set_${key}_$val [list xcircuit::parameter $h set $key $val]
        if {!$::last_ok} {
            styled set_${key}_${val}_sel $h [list xcircuit::parameter set $key $val]
        }
    }
    foreach h [list $r1 $r2 $r3] n {1 2 3} {
        if {$h ne ""} { op params_r$n [list xcircuit::parameter $h get] }
    }
    # Wire them in series between two global nets so the netlist shows the values.
    wire w1 {0 64} {0 128} {200 128} {200 64}
    wire w2 {200 -64} {200 -128} {400 -128} {400 -64}
    op vdd {xcircuit::instance make analog::vdd {0 192}}
    wire w3 {0 128} {0 192}
    op gnd {xcircuit::instance make analog::gnd {400 -192}}
    wire w4 {400 -64} {400 -192}
    wire w5 {0 -64} {0 -128}
    op gnd2 {xcircuit::instance make analog::gnd {0 -128}}
  }
  globals {
    # Global nets, info labels (netlist directives), a plain RC circuit.
    op page_label {xcircuit::page label globals}
    op vdd {xcircuit::instance make analog::vdd {0 256}}
    op res {xcircuit::instance make analog::resistor {0 128}}
    wire w1 {0 256} {0 192}
    wire w2 {0 64} {0 0}
    op node {xcircuit::label make local {{Text "mid"}} {0 0}}
    op cap {xcircuit::instance make analog::capacitor {0 -64}}
    op gnd {xcircuit::instance make analog::gnd {0 -192}}
    wire w3 {0 -128} {0 -192}
    op info_spice {xcircuit::label make info {{Text "spice:.tran 1n 100n"}} {300 0}}
    op info_sim   {xcircuit::label make info {{Text "sim:| comment"}} {300 -60}}
    op global_lbl {xcircuit::label make global {{Text "VREF"}} {-200 256}}
  }
  hier {
    # Two-level hierarchy: inverter schematic + matching symbol, used twice on a top page.
    op page_label {xcircuit::page label inv}
    op filename_inv {xcircuit::page filename case_hier}
    op pmos {xcircuit::instance make analog::pmos {0 96}}
    op nmos {xcircuit::instance make analog::nmos {0 -96}}
    op vdd  {xcircuit::instance make analog::vdd {0 160}}
    op gnd  {xcircuit::instance make analog::gnd {0 -160}}
    wire g1 {-64 96} {-64 0}
    wire g2 {-64 0} {-64 -96}
    wire g3 {-64 0} {-160 0}
    wire d1 {0 32} {0 0}
    wire d2 {0 0} {0 -32}
    wire d3 {0 0} {96 0}
    op pin_in  {xcircuit::label make pin {{Text "in"}} {-160 0}}
    op pin_out {xcircuit::label make pin {{Text "out"}} {96 0}}
    op symbol_make {xcircuit::symbol make inv}
    # "symbol make" stacks the copied pins in a column at the origin ({0 32}, {0 80}),
    # not where they are on the schematic; move them to the ends of the leads below,
    # as a user would, so instances connect at {-160 0} and {96 0}.
    foreach h [op symbol_parts {xcircuit::object parts}] {
        if {[catch {xcircuit::label $h text} t]} continue
        if {[string match "*out*" $t]} {
            op move_pin_out [list xcircuit::label $h position {96 0}]
        } elseif {[string match "*in*" $t]} {
            op move_pin_in  [list xcircuit::label $h position {-160 0}]
        }
    }
    op symbol_body {xcircuit::polygon make 4 {-128 -48} {-128 48} {64 0} {-128 -48}}
    op symbol_in   {xcircuit::polygon make 2 {-160 0} {-128 0}}
    op symbol_out  {xcircuit::polygon make 2 {64 0} {96 0}}
    op symbol_name {xcircuit::object name}
    op back_to_schematic {xcircuit::schematic goto}
    op page_make_top {xcircuit::page make top}
    op filename_top {xcircuit::page filename case_hier}
    op inst1 {xcircuit::instance make inv {0 0}}
    op inst2 {xcircuit::instance make inv {416 0}}
    wire link {96 0} {256 0}
    wire win  {-256 0} {-160 0}
    wire wout {512 0} {608 0}
    op pin_A {xcircuit::label make pin {{Text "A"}} {-256 0}}
    op pin_Y {xcircuit::label make pin {{Text "Y"}} {608 0}}
    op pages {xcircuit::page list}
  }
  bus {
    # Bus notation on pins and net labels.
    op page_label {xcircuit::page label bus}
    wire b1 {-200 0} {200 0}
    op pin_bus  {xcircuit::label make pin {{Text "data[0:3]"}} {-200 0}}
    op net_bus  {xcircuit::label make local {{Text "data[0:3]"}} {200 0}}
    wire b2 {-200 -200} {200 -200}
    op pin_bit  {xcircuit::label make pin {{Text "data[2]"}} {-200 -200}}
    op net_bit  {xcircuit::label make local {{Text "q"}} {200 -200}}
    op buschar  {xcircuit::config buschar}
  }
  multipage {
    # Three pages saved in one file; nets linked by name across pages.
    op page_label {xcircuit::page label sheet1}
    op filename_1 {xcircuit::page filename case_multipage}
    op res1 {xcircuit::instance make analog::resistor {0 0}}
    op vdd1 {xcircuit::instance make analog::vdd {0 64}}
    wire n1 {0 -64} {0 -128}
    op net1 {xcircuit::label make global {{Text "shared"}} {0 -128}}
    op page2 {xcircuit::page make sheet2}
    op filename_2 {xcircuit::page filename case_multipage}
    op res2 {xcircuit::instance make analog::resistor {0 0}}
    wire n2 {0 64} {0 128}
    op net2 {xcircuit::label make global {{Text "shared"}} {0 128}}
    op gnd2 {xcircuit::instance make analog::gnd {0 -64}}
    op page3 {xcircuit::page make notes}
    op filename_3 {xcircuit::page filename case_multipage}
    op note {xcircuit::label make normal {{Text "Page 3: notes only"}} {0 0}}
    op pages {xcircuit::page list}
    op links {xcircuit::page links}
  }
  pagesetup {
    # Page settings: orientation, scale, size, encapsulation.
    op page_label {xcircuit::page label pagesetup}
    op box {xcircuit::polygon make box {-300 -200} {300 200}}
    op text {xcircuit::label make normal {{Text "landscape, scale 0.5, A4, full page"}} {0 0}}
    op orientation {xcircuit::page orientation 90}
    op scale       {xcircuit::page scale 0.5}
    op size        {xcircuit::page size {210 x 297 mm}}
    op encaps      {xcircuit::page encapsulation full}
    op facts       {list [xcircuit::page orientation] [xcircuit::page scale] [xcircuit::page size] [xcircuit::page encapsulation]}
  }
}

op page_filename [list xcircuit::page filename case_$case]
op save [list xcircuit::page save [file join $outdir case_$case.ps]]
close $steps
exit 0
