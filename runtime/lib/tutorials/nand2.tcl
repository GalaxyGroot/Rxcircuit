# SPDX-License-Identifier: MIT
# Rxcircuit tutorial: NAND Gate
#
# A 2-input CMOS NAND gate: Y is low only while A and B are both high.
# The test goes through all four input combinations.
#
# About > Tutorials runs this file in the Tcl console; `source <this file>` does the
# same. It draws the circuit on a new page. Then type in the console:
#     simulate
#     waves v(A) v(B) v(Y)

# ---- helpers ----
namespace eval ::tut {
    # what makes each transistor upright, with its labels at the right
    variable nMOS {model nfet subs GND p_rot 0 p_jst 28 p_xps 16 p_yps 40
                   p_xps1 16 p_yps1 8 p_xps2 16 p_yps2 { -16}}
    variable pMOS {model pfet subs Vdd p_rot 0 p_jst 28 p_xps 16 p_yps 16
                   p_xps1 16 p_yps1 { -8} p_xps2 16 p_yps2 48}
}
# a transistor (nMOS or pMOS): the gate is 64 left of x y, or right of it if mirrored;
# drain and source are 64 above and below
proc ::tut::fet {type x y width length {mirrored 0}} {
    set h [instance make analoglib3::$type [list $x $y]]
    select $h
    foreach {key value} [set ::tut::$type] {parameter set $key $value}
    parameter set width $width
    parameter set length $length
    deselect
    rotate $h 270 [list $x $y]     ;# the library holds it lying on its side
    deselect
    if {$mirrored} {flip $h horizontal [list $x $y]; deselect}
}
# another part: analog::vdd, analog::gnd, generic::dot (joined wires)
proc ::tut::part {name x y} {instance make $name [list $x $y]; deselect}
# a wire through the points
proc ::tut::wire {args} {polygon make [llength $args] {*}$args; deselect}
# a net's name, with the text left or right of the point
proc ::tut::pin {name x y side} {
    set h [label make pin $name [list $x $y]]
    label $h anchor [expr {$side eq "left" ? "right" : "left"}]
    label $h anchor middle
    deselect
}
# lines for ngspice, as info labels in a box: each goes into the netlist, spice1:,
# spice2:, ... before the transistors, spice-1:, spice-2:, ... after them
proc ::tut::spice {x y lines} {
    set lines [split [string trim $lines] "\n"]
    set bottom [expr {$y - 40 * [llength $lines] - 72}]
    set h [polygon make box [list $x $y] [list [expr {$x + 1128}] $bottom]]
    polygon $h border dashed
    deselect
    label make normal "Test (these lines go into the netlist)" [list [expr {$x + 24}] [expr {$y - 40}]]
    deselect
    set y [expr {$y - 88}]
    set before 0
    set after 0
    foreach line $lines {
        set line [string trim $line]
        # models and the analysis start with a dot: they go after the transistors
        set n [expr {[string match .* $line] ? [incr after -1] : [incr before]}]
        set h [label make info "spice$n:$line" [list [expr {$x + 24}] $y]]
        label $h scale 0.7
        deselect
        incr y -40
    }
}

page make nand2
config suspend true

# ---- transistors ----
::tut::fet pMOS -160 192 2u 0.18u
::tut::fet pMOS 160 192 2u 0.18u
::tut::fet nMOS 0 -32 2u 0.18u
::tut::fet nMOS 0 -208 2u 0.18u

# ---- supply and ground ----
::tut::part analog::vdd 0 288
::tut::part analog::gnd 0 -272

# ---- wires ----
::tut::wire {-224 192} {-272 192}
::tut::wire {-160 128} {-160 64}
::tut::wire {96 192} {48 192}
::tut::wire {160 128} {160 64}
::tut::wire {-160 256} {-160 288} {160 288} {160 256}
::tut::wire {-160 64} {320 64}
::tut::wire {0 64} {0 32}
::tut::wire {0 -96} {0 -144}
::tut::wire {-64 -32} {-112 -32}
::tut::wire {-64 -208} {-112 -208}

# ---- dots where three wires meet ----
::tut::part generic::dot 0 288
::tut::part generic::dot 0 64
::tut::part generic::dot 160 64

# ---- names of the nets ----
::tut::pin A -272 192 left
::tut::pin B 48 192 left
::tut::pin Y 320 64 right
::tut::pin A -112 -32 left
::tut::pin B -112 -208 left

# ---- the test: supply, inputs, load, simple transistor models, analysis ----
::tut::spice -544 -384 {
    Vdd Vdd 0 1.8
    VA A 0 pulse(0 1.8 2n 50p 50p 1.95n 4n)
    VB B 0 pulse(0 1.8 4n 50p 50p 3.95n 8n)
    CL Y 0 10f
    .model nfet nmos level=1 vto=0.45 kp=300u lambda=0.1 cgso=0.3n cgdo=0.3n
    .model pfet pmos level=1 vto=-0.45 kp=70u lambda=0.1 cgso=0.3n cgdo=0.3n
    .tran 10p 16n
}

netlist autonumber      ;# M1, M2, ... from top to bottom
config suspend false
zoom view
zoom 0.9     ;# room for the names at the edges
puts "Drawn: NAND Gate. Next type: simulate    then: waves v(A) v(B) v(Y)"
