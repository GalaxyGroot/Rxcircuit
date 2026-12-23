# probes.tcl - the P0-6 Tcl API probes: how each xcircuit:: command answers.
#
# Data only; tools/run_probe.tcl runs one command's list. Each probe is {id script}: the
# script runs at global level in a batch XCircuit that has loaded the fixture
# (corpus/cases/case_hier.ps, page 1 "inv" current). Its result (or error text) is the
# reference answer. Probes are self-contained (they make what they need), because after a
# crash the runner restarts XCircuit and continues with the next probe.
# A probe whose id starts with "skip:" is not run; its script is the reason.
#
# Helpers available to probes (defined in run_probe.tcl):
#   mkpoly         a new 2-point polygon, returns its handle
#   mklabel        a new label, returns its handle
#   mkinst         a new analog::capacitor instance, returns its handle
#   nparts         number of elements in the current object (deselects first)
#   sel h          deselect all, select h

set probes {
action {
    {noargs        {xcircuit::action}}
    {unknown       {xcircuit::action NoSuchFunction}}
    {undo          {xcircuit::action Undo}}
    {redo          {xcircuit::action Redo}}
    {select_all    {xcircuit::action "Select All"; llength [xcircuit::select get]}}
}
standardaction {
    {noargs        {xcircuit::standardaction}}
    {bad_button    {xcircuit::standardaction 9 down}}
}
start {
    {skip:start    {re-initializes XCircuit (window set-up); not probed in batch}}
}
tag {
    {noargs        {xcircuit::tag}}
    {set           {xcircuit::tag page {set ::tagged %R}; xcircuit::tag page}}
    {fires         {set ::tagged ""; xcircuit::page label; set ::tagged}}
    {clear         {xcircuit::tag page {}; xcircuit::tag page}}
}
refresh {
    {plain         {xcircuit::refresh}}
}
library {
    {current       {xcircuit::library}}
    {list          {xcircuit::library list}}
    {list_visible  {xcircuit::library list -visible}}
    {directory     {xcircuit::library directory list}}
    {by_number     {xcircuit::library 1}}
    {by_name       {xcircuit::library Generic}}
    {handle_obj    {llength [xcircuit::library 1 handle dot]}}
    {bad_option    {xcircuit::library frobnicate}}
    {load_missing  {xcircuit::library load /nonexistent/file.lps}}
    {make          {xcircuit::library make probelib; xcircuit::library directory list}}
}
technology {
    {noargs        {xcircuit::technology}}
    {list          {lsort [xcircuit::technology list]}}
    {objects       {lsort [xcircuit::technology objects generic]}}
    {filename      {file tail [xcircuit::technology filename analog]}}
    {changed       {xcircuit::technology changed analog}}
    {writable      {xcircuit::technology writable analog}}
    {unknown_tech  {xcircuit::technology filename nosuchtech}}
    {used          {lsort [xcircuit::technology used]}}
}
loadfont {
    {noargs        {xcircuit::loadfont}}
    {known         {xcircuit::loadfont Helvetica}}
    {unknown       {xcircuit::loadfont NoSuchFont}}
}
cursor {
    {noargs        {xcircuit::cursor}}
    {arrow         {xcircuit::cursor arrow}}
    {bad           {xcircuit::cursor nosuchshape}}
}
bindkey {
    {lookup_key    {xcircuit::bindkey r}}
    {lookup_func   {xcircuit::bindkey -func Rotate}}
    {bind_new      {xcircuit::bindkey F12 "Zoom In"; xcircuit::bindkey F12}}
    {bad_function  {xcircuit::bindkey F11 NoSuchFunction}}
}
filerecover {
    {nothing       {xcircuit::filerecover}}
}
color {
    {get           {xcircuit::color get}}
    {get_all_count {llength [xcircuit::color get -all]}}
    {add_rgb       {xcircuit::color add #336699}}
    {index_rgb     {xcircuit::color index #336699}}
    {value_index   {xcircuit::color value 1}}
    {name_batch    {xcircuit::color index red}}
    {out_of_range  {xcircuit::color set 9999}}
    {set_selected  {set h [mkpoly]; sel $h; xcircuit::color set 2; xcircuit::color get}}
    {inherit       {set h [mkpoly]; sel $h; xcircuit::color set inherit; xcircuit::color get}}
}
fill {
    {get_default   {xcircuit::fill}}
    {solid         {set h [mkpoly]; sel $h; xcircuit::fill solid; xcircuit::fill}}
    {percent       {set h [mkpoly]; sel $h; xcircuit::fill 50; xcircuit::fill}}
    {opaque        {set h [mkpoly]; sel $h; xcircuit::fill opaque; xcircuit::fill}}
    {unfilled      {set h [mkpoly]; sel $h; xcircuit::fill unfilled; xcircuit::fill}}
    {bad           {xcircuit::fill 150}}
}
border {
    {get_default   {xcircuit::border}}
    {dashed        {set h [mkpoly]; sel $h; xcircuit::border dashed; xcircuit::border}}
    {width_set     {set h [mkpoly]; sel $h; xcircuit::border set 4; xcircuit::border get}}
    {closed        {set h [mkpoly]; sel $h; xcircuit::border closed; xcircuit::border}}
    {bad           {xcircuit::border wiggly}}
}
quit {
    {skip:quit     {exits XCircuit; not probed}}
}
quitnocheck {
    {skip:quitnocheck {exits XCircuit; not probed}}
}
promptsavepage {
    {batch         {xcircuit::promptsavepage}}
}
eventmode {
    {get           {xcircuit::eventmode}}
    {set_wire      {xcircuit::eventmode wire; xcircuit::eventmode}}
    {back_normal   {xcircuit::eventmode normal; xcircuit::eventmode}}
    {bad           {xcircuit::eventmode nosuchmode}}
}
delete {
    {nothing_selected {xcircuit::delete}}
    {selected      {set n [nparts]; set h [mkpoly]; sel $h; xcircuit::delete; expr {[nparts] - $n}}}
    {selected_kw   {set n [nparts]; set h [mkpoly]; sel $h; xcircuit::delete selected; expr {[nparts] - $n}}}
    {by_handle     {set n [nparts]; set h [mkpoly]; xcircuit::delete $h; expr {[nparts] - $n}}}
}
undo {
    {after_make    {set n [nparts]; mkpoly; xcircuit::undo; expr {[nparts] - $n}}}
    {series        {xcircuit::undo series}}
}
redo {
    {after_undo    {set n [nparts]; mkpoly; xcircuit::undo; xcircuit::redo; expr {[nparts] - $n}}}
}
select {
    {get_none      {xcircuit::deselect; xcircuit::select get}}
    {by_handle     {set h [mkpoly]; xcircuit::deselect; xcircuit::select $h; llength [xcircuit::select get]}}
    {here          {xcircuit::select here}}
    {bad_handle    {xcircuit::select H00000000BAD}}
}
deselect {
    {all           {set h [mkpoly]; sel $h; xcircuit::deselect; llength [xcircuit::select get]}}
    {by_handle     {set h [mkpoly]; sel $h; xcircuit::deselect $h; llength [xcircuit::select get]}}
}
copy {
    {offset        {set n [nparts]; set h [mkpoly]; sel $h; xcircuit::copy {100 0}; expr {[nparts] - $n}}}
    {selected_kw   {set n [nparts]; set h [mkpoly]; sel $h; xcircuit::copy selected {100 0}; expr {[nparts] - $n}}}
    {by_handle     {set n [nparts]; set h [mkpoly]; xcircuit::copy $h {100 0}; expr {[nparts] - $n}}}
    {nothing       {xcircuit::deselect; xcircuit::copy {10 10}}}
}
move {
    {offset        {set h [mkpoly]; sel $h; xcircuit::move {50 25}; xcircuit::polygon $h points}}
    {selected_kw   {set h [mkpoly]; sel $h; xcircuit::move selected {50 25}; xcircuit::polygon $h points}}
    {by_handle     {set h [mkpoly]; xcircuit::move $h {50 25}; xcircuit::polygon $h points}}
}
edit {
    {nothing       {xcircuit::edit}}
}
parameter {
    {allowed       {xcircuit::parameter allowed}}
    {get_page      {xcircuit::parameter get}}
    {inst_get      {set h [xcircuit::instance make analoglib3::Resistor {800 800}]; lsort -index 0 [xcircuit::parameter $h get]}}
    {inst_set      {set h [xcircuit::instance make analoglib3::Resistor {900 800}]; xcircuit::parameter $h set value 33; xcircuit::parameter $h get value}}
    {inst_type     {set h [xcircuit::instance make analoglib3::Resistor {1000 800}]; xcircuit::parameter $h type value}}
    {inst_default  {set h [xcircuit::instance make analoglib3::Resistor {1100 800}]; xcircuit::parameter $h default value}}
    {bad_key       {set h [xcircuit::instance make analoglib3::Resistor {1200 800}]; xcircuit::parameter $h get nosuchkey}}
    {inst_set_only {set h [xcircuit::instance make analoglib3::Resistor {1300 800}]; xcircuit::parameter $h set value 33}}
    {inst_get_fwd  {set h [xcircuit::instance make analoglib3::Resistor {1400 800}]; xcircuit::parameter $h set value 33; xcircuit::parameter $h get value -forward}}
    {inst_type_fwd {set h [xcircuit::instance make analoglib3::Resistor {1500 800}]; xcircuit::parameter $h type value -forward}}
}
push {
    {nothing       {xcircuit::push}}
    {instance      {set h [mkinst]; xcircuit::push $h; set r [xcircuit::object name]; xcircuit::pop; set r}}
}
pop {
    {at_top        {xcircuit::pop}}
}
rotate {
    {noargs        {xcircuit::rotate}}
    {inst_90       {set h [mkinst]; sel $h; xcircuit::rotate 90; xcircuit::element $h rotate}}
    {selected_kw   {set h [mkinst]; sel $h; xcircuit::rotate selected 90}}
    {by_handle     {set h [mkinst]; xcircuit::rotate $h 90}}
    {by_handle_pt  {set h [mkinst]; xcircuit::rotate $h 90 {0 0}}}
    {bad           {xcircuit::rotate sideways}}
}
flip {
    {noargs        {xcircuit::flip}}
    {horizontal    {set h [mkinst]; sel $h; xcircuit::flip horizontal; xcircuit::instance $h scale}}
    {bad           {xcircuit::flip diagonal}}
}
config {
    {grid          {xcircuit::config grid}}
    {snap          {xcircuit::config snap}}
    {axis          {xcircuit::config axis}}
    {coordstyle    {xcircuit::config coordstyle}}
    {buschar       {xcircuit::config buschar}}
    {manhattan     {xcircuit::config manhattan}}
    {fontnames_n   {expr {[llength [xcircuit::config fontnames]] > 0}}}
    {set_grid      {xcircuit::config grid off; xcircuit::config grid}}
    {bad           {xcircuit::config nosuchoption}}
}
page {
    {current       {xcircuit::page}}
    {list          {xcircuit::page list}}
    {label         {xcircuit::page label}}
    {by_number     {xcircuit::page 2 label}}
    {by_name       {xcircuit::page top label}}
    {filename      {file tail [xcircuit::page filename]}}
    {size          {xcircuit::page size}}
    {scale         {xcircuit::page scale}}
    {orientation   {xcircuit::page orientation}}
    {encapsulation {xcircuit::page encapsulation}}
    {bbox          {xcircuit::page bbox}}
    {links         {xcircuit::page links}}
    {goto_wrong_order {xcircuit::page goto 2; xcircuit::page label}}
    {goto_right_order {xcircuit::page 2 goto; set r [xcircuit::page label]; xcircuit::page 1 goto; set r}}
    {bad_page      {xcircuit::page 99 label}}
    {make          {xcircuit::page make probepage; set r [xcircuit::page label]; xcircuit::page 1 goto; set r}}
}
zoom {
    {get           {xcircuit::zoom}}
    {in            {xcircuit::zoom in}}
    {factor        {xcircuit::zoom 2}}
}
pan {
    {noargs        {xcircuit::pan}}
    {left          {xcircuit::pan left}}
}
element {
    {noargs        {xcircuit::element}}
    {type_poly     {set h [mkpoly]; xcircuit::element $h}}
    {type_label    {set h [mklabel]; xcircuit::element $h}}
    {type_inst     {set h [mkinst]; xcircuit::element $h}}
    {rotate_get    {set h [mkinst]; xcircuit::element $h rotate}}
    {rotate_set    {set h [mkinst]; xcircuit::element $h rotate 90; xcircuit::element $h rotate}}
    {rotate_only   {set h [mkinst]; xcircuit::element $h rotate 90}}
    {select        {set h [mkpoly]; xcircuit::element $h select; llength [xcircuit::select get]}}
    {raise         {set h [mkpoly]; xcircuit::element $h raise}}
    {flip          {set h [mkinst]; xcircuit::element $h flip vertical; xcircuit::instance $h scale}}
    {delete        {set n [nparts]; set h [mkpoly]; xcircuit::element $h delete; expr {[nparts] - $n}}}
    {color         {set h [mkpoly]; xcircuit::element $h color}}
    {bad_handle    {xcircuit::element H00000000BAD rotate}}
}
label {
    {make_normal   {xcircuit::label make normal {{Text "probe"}} {600 600}}}
    {make_pin      {xcircuit::label [xcircuit::label make pin {{Text "p1"}} {650 600}] type}}
    {make_global   {xcircuit::label [xcircuit::label make global {{Text "G"}} {700 600}] type}}
    {make_info     {xcircuit::label [xcircuit::label make info {{Text "spice:* x"}} {750 600}] type}}
    {text          {xcircuit::label [mklabel] text}}
    {list          {xcircuit::label [xcircuit::label make normal {{Text "a"} {Subscript} {Text "b"}} {800 600}] list}}
    {anchor_get    {xcircuit::label [mklabel] anchor}}
    {anchor_set    {set h [mklabel]; xcircuit::label $h anchor right; xcircuit::label $h anchor}}
    {justify_set   {set h [mklabel]; xcircuit::label $h justify center; xcircuit::label $h justify}}
    {position      {xcircuit::label [mklabel] position}}
    {font_handle   {set h [mklabel]; xcircuit::label $h font Helvetica; xcircuit::label $h font}}
    {scale_set     {set h [mklabel]; xcircuit::label $h scale 2.0; xcircuit::label $h scale}}
    {scale_get_handle {xcircuit::label [mklabel] scale}}
    {empty         {xcircuit::label make normal {} {0 0}}}
    {bad_part      {xcircuit::label make normal {{NoSuchPart x}} {0 0}}}
    {bad_font      {xcircuit::label make normal {{Font NoSuchFont} {Text x}} {0 0}}}
}
polygon {
    {make          {xcircuit::polygon [xcircuit::polygon make 3 {0 0} {100 0} {100 100}] points}}
    {make_box      {xcircuit::polygon [xcircuit::polygon make box {0 0} {50 50}] points}}
    {number        {xcircuit::polygon [mkpoly] number}}
    {wrong_count   {xcircuit::polygon make 3 {0 0} {1 1}}}
    {box_bad       {xcircuit::polygon make box {0 0} {1 1} {2 2}}}
    {bad_point     {xcircuit::polygon make 2 {0 0} {a b}}}
    {border        {set h [mkpoly]; xcircuit::polygon $h border dashed; xcircuit::polygon $h border}}
}
instance {
    {make          {xcircuit::instance make analog::nmos {400 400}}}
    {unknown_obj   {xcircuit::instance make nosuch::thing {0 0}}}
    {object        {xcircuit::instance [mkinst] object}}
    {scale_get     {xcircuit::instance [mkinst] scale}}
    {scale_set     {set h [mkinst]; xcircuit::instance $h scale 1.5; xcircuit::instance $h scale}}
    {center        {xcircuit::instance [mkinst] center}}
    {bbox          {xcircuit::instance [mkinst] bbox}}
    {netlist_flag  {xcircuit::instance [mkinst] netlist}}
}
spline {
    {make          {xcircuit::spline [xcircuit::spline make {0 0} {10 20} {30 20} {40 0}] points}}
    {wrong_count   {xcircuit::spline make {0 0} {1 1}}}
}
path {
    {make          {set a [xcircuit::polygon make 2 {0 0} {10 0}]; set b [xcircuit::polygon make 2 {10 0} {10 10}]; xcircuit::path make [list $a $b]}}
    {point         {xcircuit::path point}}
    {nothing       {xcircuit::deselect; xcircuit::path make}}
}
arc {
    {make_circle   {set h [xcircuit::arc make {0 0} 50]; list [xcircuit::arc $h radius] [xcircuit::arc $h angle]}}
    {make_partial  {set h [xcircuit::arc make {0 0} 50 30 120]; xcircuit::arc $h angle}}
    {make_ellipse  {set h [xcircuit::arc make {0 0} 50 20 0 360]; list [xcircuit::arc $h radius] [xcircuit::arc $h minor]}}
    {position      {xcircuit::arc [xcircuit::arc make {12 34} 5] position}}
    {wrong_args    {xcircuit::arc make {0 0}}}
}
graphic {
    {missing_file  {xcircuit::graphic make /nonexistent/image.ppm {0 0}}}
}
object {
    {name_top      {xcircuit::object name}}
    {parts_count   {llength [xcircuit::object parts]}}
    {bbox          {xcircuit::object bbox}}
    {make          {set h [mkpoly]; sel $h; set i [xcircuit::object make probeobj]; xcircuit::instance $i object}}
    {make_empty    {xcircuit::deselect; xcircuit::object make emptyobj}}
    {make_force    {xcircuit::deselect; xcircuit::instance [xcircuit::object make forcedobj -force] object}}
    {inst_name     {xcircuit::object [mkinst] name}}
}
here {
    {plain         {xcircuit::here}}
}
netlist {
    {write_bad     {xcircuit::netlist write nosuchformat}}
    {write_noargs  {xcircuit::netlist write}}
    {write_spice   {xcircuit::netlist write spice probe; file exists inv.probe}}
    {make          {xcircuit::netlist make}}
    {parse_spice   {xcircuit::netlist parse spice}}
    {autonumber    {xcircuit::netlist autonumber}}
    {bad_option    {xcircuit::netlist nosuchoption}}
}
symbol {
    {get_on_schematic {xcircuit::symbol get}}
    {type_schematic   {xcircuit::symbol type}}
    {make_existing    {xcircuit::symbol make inv}}
    {goto_and_back    {xcircuit::symbol goto; set r [xcircuit::object name]; xcircuit::schematic goto; list $r [xcircuit::object name]}}
}
schematic {
    {get           {xcircuit::schematic get}}
    {type          {xcircuit::schematic type}}
    {on_top_page   {xcircuit::page 2 goto; set r [xcircuit::schematic get]; xcircuit::page 1 goto; set r}}
}
spice {
    {status        {xcircuit::spice status}}
    {noargs        {xcircuit::spice}}
    {bad_option    {xcircuit::spice nosuchoption}}
}
svg {
    {write         {xcircuit::svg probe.svg; file exists probe.svg}}
    {full          {xcircuit::svg probefull.svg -full; file exists probefull.svg}}
    {bad_option    {xcircuit::svg probe2.svg -nosuch}}
}
simple {
    {skip:simple   {creates a Tk window (top-level command, not in the xcircuit namespace); not probed in batch}}
}
}
