# diag_links.tcl - after loading a file: which symbol each page is linked to, and every
# library object whose name part matches a page name.
#   xcircdnull diag_links.tcl <xcircuit-lib-dir> <file.ps>
lassign $argv libdir file
set ::batch_mode true
set ::env(XCIRCUIT_LIB_DIR) $libdir
set ::env(XCIRCUIT_SRC_DIR) $libdir
set ::env(HOME) /tmp
set ::argv {-nowrapper}
set ::argc 1
source [file join $libdir xcircuit.tcl]
xcircuit::page load $file
puts "===== [file tail $file]"
set names {}
foreach pg [xcircuit::page list] {
    xcircuit::page $pg goto
    set lbl [xcircuit::page label]
    lappend names $lbl
    if {[catch {xcircuit::symbol get} sym]} { set sym "ERR $sym" }
    puts "page $pg '$lbl' -> symbol {$sym}"
}
set libs [xcircuit::library directory list]
for {set i 1} {$i <= [llength $libs]} {incr i} {
    if {[catch {xcircuit::library $i list} objs]} continue
    foreach o $objs {
        set base [lindex [split [string map {:: \x01} $o] \x01] end]
        if {$base in $names} { puts "library $i '[lindex $libs [expr {$i-1}]]': $o" }
    }
}
exit 0
