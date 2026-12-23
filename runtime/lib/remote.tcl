#-----------------------------------------------------------------------
# remote.tcl --- Tcl socket server so an MCP server (xc_mcp/) can drive
# XCircuit, for example from Claude Code.
#
# OFF by default.  Turn it on with File > "XCircuit MCP", the MCP light in
# the info bar, or "xcircuit::remote::start" in the Tcl console.
#
# Security: anyone who can talk to this socket can run any Tcl command,
# and Tcl can run programs (exec), so:
#   - it listens on 127.0.0.1 only, on a port chosen by the system;
#   - a client must first send a random token; port and token are in
#     <home>/.xcircuit/mcp/<server_id>.json, readable by the user only;
#   - one client at a time; the file is deleted when the server stops.
# Each running XCircuit registers its own file (server_id xcircuit-<pid>),
# so several instances can be served.
#
# Protocol (both directions): frames of "<byte count>\n<UTF-8 bytes>".
#   1st client frame:   the token          reply: "ok" or "error\n<msg>"
#   then each request:  "<id>\n<script>"
#   reply:              "<id>\n<ok|error>\n<n>\n<n characters of printed
#                        output><result or error message>"
# The id lets a client ignore a late reply to a request it gave up on.
# "Printed output" is everything the command printed to stdout/stderr
# while it ran: the script's own puts, and XCircuit's messages (status
# line, warnings, errors, "Saved ...").  With the tkcon console, XCircuit
# prints into the console's master interpreter; its puts is wrapped there
# for the duration of the command (via "tkcon master"), so the messages
# still appear in the console and are also returned to the client.
#
# Remote scripts run in the application's interpreter, on the open
# drawing.  While one runs, "exit", "xcircuit::quit" and
# "xcircuit::quitnocheck" return an error instead of closing XCircuit.
#-----------------------------------------------------------------------

namespace eval xcircuit::remote {
   variable enabled 0        ;# bound to the File menu checkbutton
   variable server ""        ;# listening socket
   variable client ""        ;# connected client channel
   variable buffer ""        ;# bytes received, not yet a complete frame
   variable authed 0
   variable token ""
   variable port 0
   variable busy 0           ;# a remote script is running
   variable captured ""      ;# output printed by the running script
   variable console 0        ;# 1 while capturing in tkcon's master interpreter
   variable maxframe [expr {32 * 1024 * 1024}]
   variable server_id "xcircuit-[pid]"
}

# <home>/.xcircuit/mcp (HOME, else USERPROFILE on Windows).
proc xcircuit::remote::infodir {} {
   global env
   if {[info exists env(HOME)] && $env(HOME) ne ""} {
      set home $env(HOME)
   } elseif {[info exists env(USERPROFILE)] && $env(USERPROFILE) ne ""} {
      set home $env(USERPROFILE)
   } else {
      set home [pwd]
   }
   return [file join $home .xcircuit mcp]
}

proc xcircuit::remote::infofile {} {
   variable server_id
   return [file join [infodir] $server_id.json]
}

# 32 hex digits.  /dev/urandom where it exists; otherwise (Windows) a mix
# of clock and process values, which is weaker but the socket only
# accepts local connections anyway.
proc xcircuit::remote::newtoken {} {
   if {![catch {open /dev/urandom rb} f]} {
      set bytes [read $f 16]
      close $f
      if {[string length $bytes] == 16} {
	 binary scan $bytes H* hex
	 return $hex
      }
   }
   expr {srand(([clock clicks] ^ ([pid] << 16)) & 0x7fffffff)}
   set hex ""
   for {set i 0} {$i < 4} {incr i} {
      append hex [format %08x [expr {int(rand() * 4294967295.0) ^ ([clock clicks] & 0xffffffff)}]]
   }
   return [string range $hex 0 31]
}

proc xcircuit::remote::json_string {s} {
   set map [list \\ \\\\ \" \\\" \n \\n \r \\r \t \\t]
   return "\"[string map $map $s]\""
}

proc xcircuit::remote::writeinfo {} {
   variable port
   variable token
   variable server_id
   set dir [infodir]
   file mkdir $dir
   catch {file attributes [file dirname $dir] -permissions 0700}
   catch {file attributes $dir -permissions 0700}
   set f [infofile]
   # create with owner-only permissions before the token is written
   set fd [open $f {WRONLY CREAT TRUNC} 0600]
   catch {file attributes $f -permissions 0600}
   puts $fd "\{\"server_id\": [json_string $server_id], \"host\": \"127.0.0.1\",\
	\"port\": $port, \"token\": [json_string $token], \"pid\": [pid],\
	\"started\": [clock seconds], \"version\": 2\}"
   close $fd
   return $f
}

proc xcircuit::remote::message {text} {
   catch {puts stdout "MCP server: $text"}
}

proc xcircuit::remote::start {} {
   variable server
   variable enabled
   variable token
   variable port
   variable server_id
   if {$server ne ""} {
      set enabled 1
      return $port
   }
   if {[catch {socket -server xcircuit::remote::accept -myaddr 127.0.0.1 0} s]} {
      set enabled 0
      error "could not open the MCP socket: $s"
   }
   set server $s
   set port [lindex [fconfigure $s -sockname] 2]
   set token [newtoken]
   if {[catch {writeinfo} f]} {
      catch {close $server}
      set server ""
      set enabled 0
      error "could not write the MCP connection file: $f"
   }
   set enabled 1
   message "$server_id listening on 127.0.0.1:$port (connection file $f)"
   return $port
}

proc xcircuit::remote::stop {} {
   variable server
   variable client
   variable enabled
   variable token
   if {$client ne ""} {closeclient}
   if {$server ne ""} {
      catch {close $server}
      set server ""
      catch {file delete [infofile]}
      message "stopped"
   }
   set token ""
   set enabled 0
}

# File menu checkbutton: the variable has already been toggled.
proc xcircuit::remote::toggle {} {
   variable enabled
   if {$enabled} {
      if {[catch {start} msg]} {
	 set enabled 0
	 if {[info commands tk_messageBox] ne ""} {
	    tk_messageBox -icon error -title "XCircuit MCP" -message $msg
	 } else {
	    message $msg
	 }
      }
   } else {
      stop
   }
}

proc xcircuit::remote::status {} {
   variable server
   variable port
   variable client
   variable server_id
   if {$server eq ""} {return "off"}
   return "$server_id on 127.0.0.1:$port,\
	[expr {$client eq {} ? {no client} : {client connected}}]"
}

#-----------------------------------------------------------------------
# connections and frames
#-----------------------------------------------------------------------

proc xcircuit::remote::accept {chan addr cport} {
   variable client
   variable buffer
   variable authed
   fconfigure $chan -translation binary -blocking 0
   if {$client ne ""} {
      catch {sendframe $chan "error\nanother client is already connected"}
      catch {close $chan}
      return
   }
   set client $chan
   set buffer ""
   set authed 0
   fileevent $chan readable [list xcircuit::remote::readable $chan]
}

proc xcircuit::remote::closeclient {} {
   variable client
   variable buffer
   variable authed
   if {$client ne ""} {catch {close $client}}
   set client ""
   set buffer ""
   set authed 0
}

proc xcircuit::remote::sendframe {chan text} {
   set bytes [encoding convertto utf-8 $text]
   puts -nonewline $chan "[string length $bytes]\n"
   puts -nonewline $chan $bytes
   flush $chan
}

proc xcircuit::remote::readable {chan} {
   variable client
   variable buffer
   variable maxframe
   if {$chan ne $client} {catch {close $chan}; return}
   if {[catch {read $chan} data]} {closeclient; return}
   append buffer $data
   # take every complete frame from the buffer
   while {1} {
      set nl [string first "\n" $buffer]
      if {$nl < 0} {
	 if {[string length $buffer] > 20} {closeclient; return}  ;# no header
	 break
      }
      set header [string range $buffer 0 [expr {$nl - 1}]]
      if {[string length $header] > 10 || ![string is digit -strict $header]
	    || $header > $maxframe} {
	 closeclient
	 return
      }
      set need [expr {$nl + 1 + $header}]
      if {[string length $buffer] < $need} break
      set payload [string range $buffer [expr {$nl + 1}] [expr {$need - 1}]]
      set buffer [string range $buffer $need end]
      if {[catch {encoding convertfrom utf-8 $payload} text]} {
	 closeclient			;# not UTF-8 (Tcl 9 is strict)
	 return
      }
      handle $chan $text
      if {$chan ne $client} return     ;# closed while handling
   }
   if {[eof $chan]} {closeclient}
}

proc xcircuit::remote::handle {chan payload} {
   variable authed
   variable token
   variable busy
   if {!$authed} {
      if {$token ne "" && $payload eq $token} {
	 set authed 1
	 sendframe $chan "ok"
      } else {
	 catch {sendframe $chan "error\nbad token"}
	 closeclient
      }
      return
   }
   set nl [string first "\n" $payload]
   if {$nl < 0} {
      set id $payload
      set script ""
   } else {
      set id [string range $payload 0 [expr {$nl - 1}]]
      set script [string range $payload [expr {$nl + 1}] end]
   }
   # A script that opens a dialog runs a nested event loop, so another
   # request can arrive before it finishes: refuse it instead of nesting.
   if {$busy} {
      catch {sendframe $chan "$id\nerror\n0\nbusy: the previous command has not\
	    finished (is a dialog waiting for an answer in XCircuit?)"}
      return
   }
   set busy 1
   if {[catch {guarded_eval $script result output} code]} {
      set result "internal error: $code"
      set output ""
      set code 1
   }
   set busy 0
   set status [expr {$code ? {error} : {ok}}]
   if {[catch {sendframe $chan "$id\n$status\n[string length $output]\n$output$result"}]} {
      closeclient
      return
   }
   # show the effect of the command on screen
   after idle {catch {xcircuit::refresh}}
}

# puts replacement while a remote script runs: record what goes to
# stdout/stderr, and still print it as usual.
proc xcircuit::remote::capture_puts {args} {
   variable captured
   variable console
   set a $args
   set newline 1
   if {[lindex $a 0] eq "-nonewline"} {
      set newline 0
      set a [lrange $a 1 end]
   }
   if {[llength $a] == 1} {
      set chan stdout
   } elseif {[llength $a] == 2} {
      set chan [lindex $a 0]
   } else {
      set chan ""
   }
   if {$chan eq "stdout" || $chan eq "stderr"} {
      set text [lindex $a end]
      if {$newline} {append text "\n"}
      # with tkcon, keep one buffer (in the master) so the order is kept
      if {!$console || [catch {tkcon master [list append ::xcremote_out $text]}]} {
	 append captured $text
      }
   }
   return [uplevel 1 [linsert $args 0 ::puts_xcremote_saved]]
}

# tkcon console: XCircuit's C code prints with "puts" evaluated in the
# console's master interpreter (consoleinterp), not in this one.  Wrap the
# master's puts while a remote command runs.  Does nothing without tkcon.
proc xcircuit::remote::console_capture_start {} {
   variable console 0
   if {[info commands tkcon] eq ""} return
   set wrap {
      set ::xcremote_out ""
      if {[info commands ::xcremote_puts_saved] eq ""} {
	 rename ::puts ::xcremote_puts_saved
	 proc ::puts {args} {
	    set a $args
	    set nl 1
	    if {[lindex $a 0] eq "-nonewline"} {set nl 0; set a [lrange $a 1 end]}
	    if {[llength $a] == 1 || ([llength $a] == 2 &&
		    ([lindex $a 0] eq "stdout" || [lindex $a 0] eq "stderr"))} {
	       append ::xcremote_out [lindex $a end]
	       if {$nl} {append ::xcremote_out "\n"}
	    }
	    uplevel 1 [linsert $args 0 ::xcremote_puts_saved]
	 }
      }
   }
   if {![catch {tkcon master $wrap}]} {set console 1}
}

proc xcircuit::remote::console_capture_stop {} {
   variable console
   variable captured
   if {!$console} return
   set console 0
   set unwrap {
      if {[info commands ::xcremote_puts_saved] ne ""} {
	 rename ::puts {}
	 rename ::xcremote_puts_saved ::puts
      }
      if {![info exists ::xcremote_out]} {set ::xcremote_out ""}
      lindex [list $::xcremote_out [unset ::xcremote_out]] 0
   }
   if {![catch {tkcon master $unwrap} out]} {append captured $out}
}

# Evaluate at global level, with the commands that would close XCircuit
# replaced by ones that return an error and puts captured.  Returns 1 on
# error, 0 otherwise; sets the result and the printed output.
proc xcircuit::remote::guarded_eval {script resultvar outputvar} {
   upvar 1 $resultvar result $outputvar output
   variable captured ""
   set saved {}
   foreach c {::exit ::xcircuit::quit ::xcircuit::quitnocheck} {
      if {[info commands $c] ne ""} {
	 set keep ${c}_xcremote_saved
	 rename $c $keep
	 proc $c {args} [list error "$c is disabled for remote clients (it would close XCircuit)"]
	 lappend saved $c $keep
      }
   }
   rename ::puts ::puts_xcremote_saved
   interp alias {} ::puts {} ::xcircuit::remote::capture_puts
   console_capture_start
   set code [catch {uplevel #0 $script} result]
   console_capture_stop
   interp alias {} ::puts {}
   rename ::puts_xcremote_saved ::puts
   foreach {c keep} $saved {
      catch {rename $c {}}
      rename $keep $c
   }
   set output $captured
   set captured ""
   return [expr {$code == 1}]
}

#-----------------------------------------------------------------------
# Status light in each window's info bar (created by wrapper.tcl):
# a green dot when the server is on, grey when off; click to toggle.
# It follows ::xcircuit::remote::enabled, like the File menu checkbutton.
#-----------------------------------------------------------------------

proc xcircuit::remote::dot {color} {
   set img xcmcp_dot_$color
   if {[lsearch -exact [image names] $img] < 0} {
      image create photo $img -width 10 -height 10
      for {set y 0} {$y < 10} {incr y} {
	 for {set x 0} {$x < 10} {incr x} {
	    if {($x - 4.5) * ($x - 4.5) + ($y - 4.5) * ($y - 4.5) <= 20.0} {
	       $img put $color -to $x $y [expr {$x + 1}] [expr {$y + 1}]
	    }
	 }
      }
   }
   return $img
}

proc xcircuit::remote::make_indicator {w} {
   button $w -text "MCP" -compound left -font {Helvetica 7} -padx 2 -pady 0 \
	-command xcircuit::remote::click_indicator
   update_indicators
   return $w
}

proc xcircuit::remote::click_indicator {} {
   variable enabled
   set enabled [expr {!$enabled}]
   toggle
}

proc xcircuit::remote::update_indicators {args} {
   variable enabled
   if {[info commands image] eq "" || [info commands winfo] eq ""} return  ;# no Tk
   set img [dot [expr {$enabled ? "green3" : "gray60"}]]
   foreach w [info commands *.infobar.mcp] {
      if {[winfo exists $w]} {$w configure -image $img}
   }
}

trace add variable ::xcircuit::remote::enabled write xcircuit::remote::update_indicators
