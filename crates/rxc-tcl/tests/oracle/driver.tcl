# SPDX-License-Identifier: MIT
# Runs one corpus case under a real tclsh: same driver as tests/corpus.rs.
set f [open [lindex $argv 0]]
fconfigure $f -encoding utf-8
set s [read $f]
close $f
fconfigure stdout -encoding utf-8 -translation lf
set rc [catch {uplevel #0 $s} res]
puts -nonewline "rc=$rc $res"
