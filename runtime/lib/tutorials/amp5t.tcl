# SPDX-License-Identifier: MIT
# Rxcircuit tutorial: 5-Transistor Amplifier
#
# A 5-transistor amplifier: a differential pair, a current-mirror load and a tail
# current source set by Vbias. inp has 1 V of AC, so v(out) is the gain in dB.
#
# About > Tutorials runs this file in the Tcl console; `source <this file>` does the
# same. It draws the circuit on a new page. Then type in the console:
#     simulate
#     waves v(out) vp(out)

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

page make amp5t
config suspend true

# ---- transistors ----
::tut::fet nMOS 0 -288 10u 1u
::tut::fet nMOS -160 -96 20u 1u
::tut::fet nMOS 160 -96 20u 1u
::tut::fet pMOS -160 160 20u 1u 1
::tut::fet pMOS 160 160 20u 1u

# ---- supply and ground ----
::tut::part analog::gnd 0 -352
::tut::part analog::vdd 0 256

# ---- wires ----
::tut::wire {-64 -288} {-128 -288}
::tut::wire {-160 -160} {-160 -208} {160 -208} {160 -160}
::tut::wire {0 -208} {0 -224}
::tut::wire {-224 -96} {-288 -96}
::tut::wire {96 -96} {64 -96}
::tut::wire {-96 160} {96 160}
::tut::wire {-160 96} {-160 -32}
::tut::wire {160 96} {160 -32}
::tut::wire {0 160} {0 16} {-160 16}
::tut::wire {160 16} {336 16}
::tut::wire {-160 224} {-160 256} {160 256} {160 224}

# ---- dots where three wires meet ----
::tut::part generic::dot 0 -208
::tut::part generic::dot 0 160
::tut::part generic::dot -160 16
::tut::part generic::dot 160 16
::tut::part generic::dot 0 256

# ---- names of the nets ----
::tut::pin Vbias -128 -288 left
::tut::pin inp -288 -96 left
::tut::pin inn 64 -96 left
::tut::pin out 336 16 right

# ---- the test: supply, inputs, load, simple transistor models, analysis ----
::tut::spice -544 -464 {
    Vdd Vdd 0 1.8
    Vb Vbias 0 0.6
    Vip inp 0 dc 0.9 ac 1
    Vin inn 0 dc 0.9
    CL out 0 1p
    .model nfet nmos level=1 vto=0.45 kp=300u lambda=0.1 cgso=0.3n cgdo=0.3n
    .model pfet pmos level=1 vto=-0.45 kp=70u lambda=0.1 cgso=0.3n cgdo=0.3n
    .ac dec 20 1k 10g
}

netlist autonumber      ;# M1, M2, ... from top to bottom
config suspend false
zoom view
zoom 0.9     ;# room for the names at the edges
puts "Drawn: 5-Transistor Amplifier. Next type: simulate    then: waves v(out) vp(out)"
