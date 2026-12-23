# xcargs.tcl - set ::argv / ::argc from the launcher's environment, as DATA.
# The launchers used to paste "$*" into Tcl source, which broke on spaces and
# let characters such as ] ; $ in a file name run as Tcl code.
#   XC_ARGV      one argument per line (sh launchers)
#   XC_ARGV_RAW  the raw command line (xcircuit.bat): words, "double quoted" allowed
proc xcircuit_launch_args {} {
    global env
    set out {}
    if {[info exists env(XC_ARGV_RAW)]} {
	foreach w [regexp -all -inline {"[^"]*"|[^[:space:]]+} $env(XC_ARGV_RAW)] {
	    lappend out [string map {{"} {}} $w]
	}
    } elseif {[info exists env(XC_ARGV)] && $env(XC_ARGV) ne ""} {
	set out [split $env(XC_ARGV) "\n"]
    }
    return $out
}
set argv [xcircuit_launch_args]
set argc [llength $argv]
