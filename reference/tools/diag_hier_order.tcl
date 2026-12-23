# diag_hier_order.tcl - does netlisting a subcircuit page first break the parent's netlist?
#   xcircdnull diag_hier_order.tcl <xcircuit-lib-dir> <file.ps> <top-first|sub-first>
# Loads the file, writes the spice netlist of page 2 (top) either first or after page 1
# (the subcircuit), and prints it.
lassign $argv libdir file order
set ::batch_mode true
set ::env(XCIRCUIT_LIB_DIR) $libdir
set ::env(XCIRCUIT_SRC_DIR) $libdir
set ::env(HOME) /tmp
set ::argv {-nowrapper}
set ::argc 1
source [file join $libdir xcircuit.tcl]
set dir [file join /tmp diag_$order]
file mkdir $dir
cd $dir
xcircuit::page load $file
if {$order eq "sub-first"} {
    xcircuit::page 1 goto
    xcircuit::netlist write spice
}
xcircuit::page 2 goto
xcircuit::netlist write spice
puts "===== $order: [xcircuit::page label]"
foreach f [lsort [glob *.spice]] {
    set h [open $f]; puts "--- $f\n[read $h]"; close $h
}
exit 0
