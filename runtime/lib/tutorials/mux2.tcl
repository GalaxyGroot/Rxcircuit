# SPDX-License-Identifier: MIT
# Rxcircuit tutorial: 2-to-1 Multiplexer
#
# A 2-to-1 multiplexer: Y follows A while S is low, and B while S is high. An
# inverter makes SB, the opposite of S, for two transmission gates.
#
# About > Tutorials runs this file in the Tcl console; `source <this file>` does the
# same. It draws the circuit on a new page. Then type in the console:
#     simulate
#     waves v(A) v(B) v(S) v(Y)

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

page make mux2
config suspend true

# ---- transistors ----
::tut::fet pMOS -608 128 2u 0.18u
::tut::fet nMOS -608 -128 1u 0.18u
::tut::fet pMOS -224 0 2u 0.18u
::tut::fet nMOS 32 0 1u 0.18u
::tut::fet pMOS 384 0 2u 0.18u
::tut::fet nMOS 640 0 1u 0.18u

# ---- supply and ground ----
::tut::part analog::vdd -608 192
::tut::part analog::gnd -608 -192

# ---- wires ----
::tut::wire {-608 64} {-608 -64}
::tut::wire {-608 0} {-448 0}
::tut::wire {-672 128} {-736 128} {-736 -128} {-672 -128}
::tut::wire {-864 0} {-736 0}
::tut::wire {-288 0} {-320 0}
::tut::wire {-224 64} {-224 112}
::tut::wire {-224 -64} {-224 -112}
::tut::wire {-32 0} {-64 0}
::tut::wire {32 64} {32 112}
::tut::wire {32 -64} {32 -112}
::tut::wire {-224 112} {32 112}
::tut::wire {-224 -112} {32 -112}
::tut::wire {320 0} {288 0}
::tut::wire {384 64} {384 112}
::tut::wire {384 -64} {384 -112}
::tut::wire {576 0} {544 0}
::tut::wire {640 64} {640 112}
::tut::wire {640 -64} {640 -112}
::tut::wire {384 112} {640 112}
::tut::wire {384 -112} {640 -112}
::tut::wire {-96 112} {-96 192} {-288 192}
::tut::wire {-96 -112} {-96 -192}
::tut::wire {512 112} {512 192} {320 192}
::tut::wire {512 -112} {512 -192}
::tut::wire {-96 -192} {800 -192}

# ---- dots where three wires meet ----
::tut::part generic::dot -608 0
::tut::part generic::dot -736 0
::tut::part generic::dot -96 112
::tut::part generic::dot -96 -112
::tut::part generic::dot 512 112
::tut::part generic::dot 512 -112
::tut::part generic::dot 512 -192

# ---- names of the nets ----
::tut::pin SB -448 0 right
::tut::pin S -864 0 left
::tut::pin S -320 0 left
::tut::pin SB -64 0 left
::tut::pin SB 288 0 left
::tut::pin S 544 0 left
::tut::pin A -288 192 left
::tut::pin B 320 192 left
::tut::pin Y 800 -192 right

# ---- the test: supply, inputs, load, simple transistor models, analysis ----
::tut::spice -864 -304 {
    Vdd Vdd 0 1.8
    VA A 0 pulse(0 1.8 0.5n 50p 50p 0.45n 1n)
    VB B 0 pulse(0 1.8 1n 50p 50p 1.95n 4n)
    VS S 0 pulse(0 1.8 8n 50p 50p 7.95n 16n)
    CL Y 0 10f
    .model nfet nmos level=1 vto=0.45 kp=300u lambda=0.1 cgso=0.3n cgdo=0.3n
    .model pfet pmos level=1 vto=-0.45 kp=70u lambda=0.1 cgso=0.3n cgdo=0.3n
    .tran 10p 16n
}

netlist autonumber      ;# M1, M2, ... from top to bottom
config suspend false
zoom view
zoom 0.9     ;# room for the names at the edges
puts "Drawn: 2-to-1 Multiplexer. Next type: simulate    then: waves v(A) v(B) v(S) v(Y)"
