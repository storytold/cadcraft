# CADCraft roadmap detail

> **Last reviewed:** 2026-12-24 · **Last updated:** 2026-12-24 · **Change:** minor (alpha gate evidence, current focus, partial re-score and beta states updated against main 00ac0202; no verdict changed; previously: alpha gate evidence in the starts and print rows updated from the closed reports #1724, #1631, #3222, #1780 and #3216, #3686 merged, the desktop open's cancel and progress (#3850) and the confirmation requests of 2026-12-11; no verdict changed; previously minor: alpha gate evidence, current focus and the blocks and languages checklist items updated for what merged from 2026-11-25 to 2026-12-01; no verdict changed; previously minor: alpha gate evidence and the blocks checklist item updated for what merged from 2026-11-21 to 2026-11-25; no verdict changed; previously minor: alpha gate evidence updated for what merged on 2026-11-19 and 2026-11-20; no row changes its verdict until the reporters confirm; previously major: alpha gate revised from user reports: six rows, Windows first; current focus re-ranked into three tiers; percentages and hours not re-scored; previously minor: re-audit against main 41d9b5e95) · **Target:** Autodesk AutoCAD 2027

Forward-looking plan: milestones with status, the current focus, and what comes next with
estimates. The summary is [ROADMAP.md](../ROADMAP.md); the work items behind every line are in
[gaps.md](gaps.md); numbers come from [target-app-parity.md](target-app-parity.md). Hours are
Opus 5.5 agent-hours.

## Current focus

Work is ranked in three tiers. A higher tier goes first whenever it has work. Within a tier, a fix
already written and waiting in a pull request lands before new work starts, first-party or not.

1. **Urgent: security fixes, leaks, crashes and lost work.** The security-audit findings
   still open (#1922, #1925, #1931 and #1935 of #1919–#1935, on 2026-12-24) are checked against the
   input limits that landed on 2026-11-11, then closed or fixed; #1276 fixed the crafted-handle overwrite (#1921). The hostile-input fixes #2820, #2821 and #2765 landed on
   2026-11-20 (#3304, #3305). Crashes and hangs with a reproduction come next: #1603 (web, large DXF;
   the display list, the selection highlight and plot style outlines are bounded since #3594 and #3622,
   and the issue stays open), while #2174's DWG with 3D content no longer crashes but is not drawn in full. Startup on older Intel Macs (#2146) is closed: the reporter
   says 0.22.1 starts on their Mac, and the likely fix is #3686.
2. **Parity with AutoCAD.** The failing [alpha gate](#alpha-gate) rows in their order, then the
   [beta checklist](#beta-checklist), apart from the checklist items named under tier 3. 576 pull requests were open on the morning of 2026-12-24 (38 of them
   drafts; 586 on 2026-12-01, when about 230 were mergeable, passed CI and were small).
3. **Lower priority.** Work that affects fewer people and that nothing breaks without: dynamic-block
   authoring, the leftovers of editing an xref in place (landed in #3352), exact ellipse and spline geometry, prompt options that need
   3D, and menu breadth as a number.

Done from the previous focus list: precision input (U1–U3; #379, #393, #441, #60, #519), the prompt
options of the most-used commands (#397, #408, #547, #558, #559), autosave, recovery, AUDIT and
RECOVER on the desktop (#406, #416), the Block Editor and REFEDIT, xref attach, plot styles with a plot
dialog and preview (#824, #818, #525, #410, #160, #186).

## Alpha gate

What a drafter needs before CADCraft can be tried on real work. CADCraft is **pre-alpha** because five
of the six rows fail. Revised on 2026-11-19 from user reports: of the issues open or closed in the
last 30 days, about 525 describe the reporter's own drawings, hardware or workflow (98 of them relayed
from Discord), and the ones that name a platform name Windows 135 times, Linux 57, macOS 36 and the
web build 14. Main platform: Windows; macOS, Linux, FreeBSD and the web build stay supported. The
evidence has limits: there is no telemetry, and someone whose copy never starts rarely files an issue.

A report counts as passed when a fix for its cause is on main and its reporter has not said that it
still fails (rule of 2026-12-24). A report nobody has fixed, and a condition of "Passes when" that
nobody has tried, still hold the row. Fixes that no reporter has confirmed stay named as
unconfirmed, and a reporter who writes that it still fails reopens the row.

| Row | Passes? | Evidence | Passes when |
|---|---|---|---|
| It starts on the hardware people have | **no** | Black window or a crash at startup on older Intel graphics, older macOS and some virtual machines (#1724, #1631, #3222, #1780 and #2146 closed); #1631 (the Metal shader language version) was fixed by #3781, and a user reports that 0.22.1 works on a 2015 MacBook Pro under OpenCore Legacy Patcher (2026-12-19); `CADCRAFT_STENCIL=0` starts without a stencil buffer (#3336); since #3685 (in #3692) a failed start tries OpenGL alone, then a software adapter, with and without a stencil buffer, and an offscreen read-back catches a stencil buffer that draws nothing; on Windows, WARP is deferred while OpenGL may still have a hardware renderer (#4035, for #4021, in the nightlies only; not yet run on a GPU without DirectX 12); the fallback is confirmed on Linux with Intel HD 2500 and HD 3000 graphics (#1724, #3222, #1780); it is not confirmed on Windows; #3686 leaves out wgpu's indirect-call validation; the reporter of #2146 says 0.22.1 starts on their older Intel Mac (2026-12-18); drivers that crash or hang and a black window from presenting are not covered; what holds the row: #2622 is open (on 0.15.1, inside a VMware virtual machine, drawn objects were invisible with the default DirectX 12 renderer and OpenGL had to be chosen by hand; the start-up check only clears a small target, so it would not notice this; whether #4035 covers it is not known, and a retest was asked for on 2026-12-24), and no confirmation of a working drawing area on Windows with old Intel graphics is recorded (#3922, lines invisible on HD 4000 under Windows 10, is open) | It reaches a usable drawing area on Windows 10 and 11 with old integrated graphics, in a virtual machine, and on the supported macOS and Linux versions, choosing a fallback renderer by itself |
| It opens the DWG and DXF files people already have, correctly and in reasonable time | **no** | Large DWGs can still be refused at the shared DWG library's size limit (#3102, #2633, #1088 open; #1088 counts as passed under the rule, unconfirmed: #4006 retries through binary DXF, and that file is not shown to fit the limit); since 0.22.0 (#4006) a DWG over the limit as text is read through binary DXF, and the #3102 reporter's 172 MB file opens but is slow to work with; a typed OPEN reads in the background (#3343), and since #3850 a desktop open (a typed OPEN or File ▸ Open of a path, not the web build's file picker) shows its stage and progress and can be cancelled (#3830 continues: a DWG's conversion can't be stopped once it starts); a layout's paper units are explicit and kept since #3309 (#2836 and #1672 closed); objects from other applications in a DXF are drawn from their proxy graphics (#2697, #3435, #3437; follow-ups #3483) and dimensions kept as read draw from their `*D` block (#3439); a DWG with 3D content opens, but some of its 3D objects are not drawn (#2174); the corpus holds four files, all written by CADCraft; `cargo xtask corpus` can check them against a baseline (#4144), but CI does not run it (#4145 open) | A corpus of files made by AutoCAD and other CAD programs opens in CI with its objects, layouts, viewports and units right, compared with what the program that wrote it shows; a large file opens or says clearly why not; content we don't model is kept and never crashes |
| Saving loses nothing, and other CAD programs open the result | **no** | DXF keeps what we don't model (#528); other applications' objects are kept as proxies (#2917, #2919, #2654); through DWG, custom-class objects without data for the version written are still dropped; an edited dimension keeps its values on save (#3335); saves keep every layout's plot settings (#3390; Plot transparency is still not saved), table cell text in DXF 2007 and later (#3392; #1162 closed), hatch boundary path flags (#3389), fit text (#3391), registered applications (#2918) and the `*D` block of a kept dimension (#3439; #1161 closed), and since #3689 and #3692 covered cell text (#3520), WIPEOUTFRAME (#3611; #3440 closed), each layout's LAYOUT flags (#3668), the `*Active` VPORT group 72 (#3670), attributes on layer 0 (#3613; #3492 closed) and DIMLFAC in stored measurements (#3540; #3485 closed); RENAME keeps foreign data (#1020); REFCLOSE Save writes an xref back and names what it could not keep (#3352); fixes for files AutoCAD or BricsCAD refuse landed on 2026-11-20 (#2904, #1687, #3234, #1728, #2882), named page setups are read and written (#3914, in the nightlies only); #4601 (AutoCAD 2027 refuses a saved DWG, fix #4744 open) and #3451 (AutoCAD can't switch layouts in a saved DWG) are open; #3303 (a saved DWG that crashed AutoCAD 2021) does not hold this row, by decision of 2026-12-24: its DXF half is fixed (#2904), the DWG half can't be reproduced and the file is gone; the issue stays open; the 172 MB drawing of #3102 can't be saved as DWG (over the size limit) and the DXF written from it is over the limit for opening; never checked against a corpus in AutoCAD | The corpus round-trips with every object kept and its geometry and properties unchanged, a save names anything it could not keep, and AutoCAD opens the saved files without a recovery prompt |
| Input feels like AutoCAD for Windows | **partial, blocking** | Running snaps, polar, ortho, coordinate entry, tracking, FROM/M2P/TK and dynamic input work, and Tab cycles every object snap candidate under the cursor (#1673); landed on 2026-11-20: a click counts where the button goes down (#3307; #1001, #2092), a quick right-click and Space act as Enter (#3307; #1387), a double-click edits TEXT, attribute definitions and dimension text in place (#3345; #842 stays open for table cells); #1001 reported success; in #2092 click-move-click was confirmed, and for the fast press-drag-release left over (#4328), #4330 (in the nightlies only) now closes a sweep of 150 points or more, not yet confirmed; the quick right-click check in #1387 (closed) still awaits confirmation; #2813 (a click sometimes ignored) is open and #3307 covers the slow click found there, not confirmed; #3604 (two-click selection while the mouse moves) counts as passed by decision of 2026-12-24, not as a confirmed fix: it could not be made to fail in 136 combinations, and the reporter has not answered the question of 2026-12-01 about their version; what holds the row is #3074 alone: a reporter wrote on 2026-12-12 that on 0.21.0 a right-click after typing a new command repeats the previous one; on main the typed command is entered with the default settings, and not with time-sensitive right-click off and "Repeat last command" chosen (#4761, merged on 2026-12-24 after the main this was scored on, fixes that; whether it is the reporter's setting is not known, and they have not retried) | A click counts while the pointer moves; right-click and Space repeat or confirm as set in Options; a double-click edits text, multiline text and dimension text in place |
| Draft, dimension and annotate a sheet, with styles | partial, not blocking | All core DIM types, associativity, the Dimension Style Manager (#1460), TEXT/MTEXT, MLEADER, tables, the in-place MTEXT editor, the Array window (#3394), blocks with attributes (ATTDIA's Edit Attributes dialog on INSERT, #3411), xrefs, the Block Editor and REFEDIT (on xrefs too since #3352) work, and QLEADER runs at the command line (#2740); a few prompt options still print "not available yet" ([gaps.md](gaps.md) F1, which now lists QLEADER Settings); ellipse and spline intersections are approximate | No "not available yet" in the most-used draw, modify and annotate commands, apart from options that need 3D |
| Lay out and print a sheet at scale, and the interface can always be restored | **partial, blocking** | Layers, layouts, viewports, page setups, PDF output, plot styles, the Plot dialog, preview and PUBLISH work; system printers print through CUPS and the Windows spooler (#3899, in the nightlies only); plots from Model printed 1:1 on paper on a macOS CUPS printer (99.5 × 50 mm for 100 × 50, the difference being the printer's) and, reported on #3899, on Windows (exactly 100 × 50 mm on one physical printer; sheets from two matched their plotted PDFs within 0.2%); left: no measured print of a layout sheet or through the Plot dialog by hand is reported, a printer that is asleep can be missing from the Windows list until it wakes, #3821 (a layout ignores Center the plot and the offset) and #3072 ("unknown plotter" for a layout saved with another program's device) are open, #3465 (printer not detected, filed before #3899) counts as passed under the rule, unconfirmed, and restoring everything is not yet one command (Options, the Profiles tab, then Reset to Defaults, and OPTIONS can't be typed on the Start page); MENUBAR, TOOLBAR and Options ▸ Reset bring a hidden menu bar and closed panels back (#3308; #1240 closed), Alt or a right-click on the tool bar strip brings the menu bar back (#4109, in the nightlies only), and metric sheets are in millimetres (#3309) | A metric sheet prints 1:1 on a system printer, and one command or key restores the menu bar and default panels from any state |

Moved to the beta checklist on 2026-11-19, with the reports behind each: dynamic-block authoring (none),
editing an xref in place (one), exact ellipse and spline intersections (one).

Ready for real work is ≈ 39% (partly re-scored on 2026-12-24), also under the ~40% alpha bar. The
≈ 125–190 h estimate was made for the previous gate and is not re-estimated for this one.

## Beta checklist

Beta means: close to feature complete for mainstream 2D work, opens and saves DWG reliably,
remaining gaps are known bugs and edge features (≈ 75% ready for real work).

| Item | State | Est. |
|---|---|---|
| DWG/DXF: nothing lost on save; MULTILEADER native; version choice; code pages; real-file corpus green; verified in AutoCAD | partial (DXF lossless #528, MULTILEADER #459, version choice #421, code pages #505 landed; corpus baseline check #4144, not run in CI and with no files from other programs; AutoCAD check not started) | 50–75 |
| 2D geometry exact for ellipses and splines; polyline offset correct; relative tolerances | not started | 50–80 |
| Precision input at AutoCAD level (tracking, dynamic input, overrides, point modifiers, grips, selection keywords, context menus) | partial | 90–140 |
| Every Draw/Modify prompt option works; associative arrays | partial | 40–60 |
| Annotation depth: DIMSTYLE manager and variables, missing DIM commands, in-place MTEXT, fields, MLEADER editing, annotative scaling, tables | partial | 90–130 |
| Xrefs, block editor, dynamic blocks, groups, attribute tools | partial (xrefs, Block Editor, REFEDIT, groups, attribute tools and dynamic block references landed (rotation, flip, array, scale, alignment and lookup actions since #3424), XCLIP included; xrefs edited in place and written back since #3352 (not on the web); authoring not started) | 90–135 |
| Plot styles, plot preview, PUBLISH, non-rectangular viewports | partial | 30–45 |
| Autosave, recovery, AUDIT/RECOVER, Options dialog, templates, SHX, user `.lin`/`.pat` | partial | 40–60 |
| AutoLISP core subset and SCRIPT | done (AutoLISP #758, SCRIPT #693); Visual LISP, DCL and reactors to come | 30–50 |
| Catalog plus AutoCAD for Mac's languages | partial (25 catalog files on 2026-12-24 (Tamil needs a Tamil font, installed or from craft-fonts), six of AutoCAD for Mac's seven other languages; Japanese and the catalog extension not started) | 30–45 |
| Stability: CI gate, issue backlog, command smoke sweep, geometry fuzzing | partial | 30–50 |
| Platforms: web open/save, Windows/Linux runtime checks; performance at 1M entities and large DWG | partial | 20–35 |
| **Total to beta** | | **≈ 600–930** |

About 70% of this parallelises across 4–6 agents (one per row), so elapsed time is roughly
150–250 hours.

## Milestones

Status re-scored on 2026-10-10 by depth, not presence (the 2026-10-07 percentages, reported by the
agents that built each milestone, are in the progress log of [ROADMAP.md](../ROADMAP.md)). Only M6
was re-scored on 2026-12-24.

| # | Milestone | Status | Remaining (h) |
|---|---|---|---|
| M0 | Skeleton and vertical slice: workspace, AutoCAD-style UI, command line, draw/modify basics, DXF, CLI, MCP, web | done | — |
| M1 | Drafting core: every 2D Draw command and option, dynamic input, object snap tracking, snap overrides | ≈ 55% (percentage from 2026-10-10 and not re-scored: tracking, dynamic input and overrides have landed since) | 35–55 |
| M2 | Modify: grips, PEDIT, SPLINEDIT, LENGTHEN, BLEND, ALIGN, associative arrays, trim/extend for all curves, MATCHPROP UI | ≈ 50% | 45–70 |
| M3 | Layers and properties | ≈ 70% (not re-scored; the layer bugs #71–#75 and #87 named on 2026-10-10 are closed) | 10–15 |
| M4 | Annotation: DIM*, DIMSTYLE manager, MLEADER, in-place MTEXT, fields, tables, annotative scaling, SHX | ≈ 40% | 90–130 |
| M5 | Hatch and blocks: hatch depth, block editor, dynamic blocks, xrefs, groups, attributes | ≈ 30% | 105–160 |
| M6 | Layouts and plotting: viewports, page setups, plot styles, preview, PUBLISH | ≈ 40% | 35–50 |
| M7 | Files: DWG/DXF fidelity and versions, RECOVER/AUDIT, templates, autosave, ETRANSMIT, underlays | ≈ 30% | 170–280 (incl. other formats) |
| M8 | Inquiry and utilities, OPTIONS, customisation | ≈ 25% | 45–70 |
| M9 | Parametric | ≈ 50% | 20–30 |
| M10 | Performance: 1M entities at 60 fps, large DWG loads | ≈ 60% (internal numbers only) | 20–40 |
| M11 | 3D: UCS, orbit, visual styles, solids, surfaces, meshes, sections, rendering | ≈ 2% | 300–450 |
| M12 | Automation: AutoLISP, SCRIPT, action recorder, sheet sets, Express Tools | ≈ 15% (percentage from 2026-10-10 and not re-scored; MCP, CLI, control channel, AutoLISP core #855 and SCRIPT #693 done) | 130–220 |
| M13 | 1.0 polish: preferences, workspaces, localisation, accessibility, signed packages, docs | ≈ 15% (signed packages for every platform exist; themes done; string catalog with 25 language files, live language switching, #36; percentage from 2026-10-10 and not re-scored) | 110–170 |
| — | Geometry precision (cross-cutting, see [geometry-parity.md](geometry-parity.md)) | ≈ 40% | 70–110 |
| — | AI features | ≈ 0% in-app | 40–80 |
| | **Remaining to full parity** | | **≈ 1,300–2,100** |

Milestone rows overlap a little with the cross-cutting rows; the total is the dimension sum in
[target-app-parity.md](target-app-parity.md), not the column sum.

## After beta

3D foundations (UCS, 3D views, orbit, then solids per `plan/adr/0001`), sheet sets, the full
AutoLISP surface, AI features with openly licensed local models, and every remaining language.

## Revision history

| Date | Change | Summary |
|---|---|---|
| 2026-12-24 | minor | Against main 00ac0202: alpha gate evidence for the starts (#2146 closed), opens (large DWG through binary DXF, corpus baseline #4144), saving (#3914, #3303), input (#4330) and print (#3899, #4109) rows; no verdict changed (five of six fail); second pass the same day: the rule for reports fixed on main is written into the gate, #3604 no longer holds the input row and #3303 no longer holds the save row, #1631 is confirmed; current focus and open-PR count (576); ready ≈ 39%; M6 35 → 40; beta DWG/DXF and languages states; hours not re-estimated |
| 2026-12-11 | minor | Alpha gate evidence: the automatic fallback renderer is confirmed on Linux with Intel HD 2500 and HD 3000 graphics (#1724, #3222, #1780); #1631 is closed by #3781; #3686 (merged 2026-12-11) leaves out wgpu's indirect-call validation and waits for a reporter on an older Intel Mac (#2146, asked on 2026-12-11); drivers that crash or hang are still not covered; the opens row: a desktop open (not the web build's file picker) can be cancelled and shows its progress (#3850; #3830); the input row: recorded reporter confirmation in #1001, partial confirmation and the remaining fast-drag gap in #2092, and the outstanding check in #1387; #3216 removed from the print row, because the shrink came from a PDF reader's page scaling; current focus updated to match. No verdict changed |
| 2026-12-01 | minor | Alpha gate evidence updated for what merged from 2026-11-25 to 2026-12-01: the automatic fallback renderer in the starts row (#3685, not yet confirmed by reporters); proxy-graphics follow-ups (#3483); what saves keep (#3520, #3611, #3668, #3670, #3613, #3540, #1020) and the xref write-back (#3352); REFEDIT on xrefs and QLEADER in the drafting row (#3352, #2740); current focus: #1603 bounded but open (#3594, #3622), xref editing in place landed; beta checklist blocks item (#3352) and languages item (twenty catalogs: Polish, Tamil). No verdict changed; pull-request count 602 → 586 |
| 2026-11-25 | minor | Alpha gate evidence updated for what merged from 2026-11-21 to 2026-11-25: proxy graphics (#2697, #3435, #3437) and kept dimensions (#3439) in the opens row; layout plot settings, table cell text, hatch flags, fit text and registered applications kept on save (#3390, #3392, #3389, #3391, #2918); Tab through every snap candidate (#1673); the Array window and ATTDIA dialog (#3394, #3411); beta checklist blocks item (dynamic block reference actions, #3424). No verdict changed; pull-request count 661 → 602 |
| 2026-11-20 | minor | Alpha gate evidence updated for what merged on 2026-11-19 and 2026-11-20: the stencil switch (#3336), typed OPEN in the background (#3343), paper units (#3309), dimension values kept on save (#3335), clicks while moving and right-click or Space as Enter (#3307), in-place text editing (#3345), the interface reset (#3308). No verdict changed: the input row waits for confirmation from the reporters; pull-request count 714 → 661 |
| 2026-11-19 | major | Alpha gate revised from user reports: six rows (starts on common hardware; opens existing files; saves without loss; input feel; draft and annotate with styles; print at scale and a restorable interface), main platform Windows; dynamic-block authoring, xref editing in place and exact curve geometry counted under beta only; current focus re-ranked into three tiers; percentages and hours not re-scored |
| 2026-10-24 | minor | Re-audit against main 41d9b5e95: alpha-gate evidence, CI gate (#1987), beta-checklist states, open-PR and catalog counts re-checked against main 41d9b5e95; percentages and hours not re-scored |
| 2026-10-13 | minor | Re-audit against main e707ab4d: alpha-gate evidence for drafting, annotation, blocks and DWG rows; beta-checklist states for DWG/DXF, blocks and languages; current-focus items 4–7; milestone notes M1, M12, M13; percentages and hours not re-scored |
| 2026-10-12 | minor | Block Editor for static blocks landed: "Use blocks" evidence updated; status and hours unchanged (REFEDIT and dynamic blocks remain) |
| 2026-10-11 | minor | Alpha-gate evidence refreshed for merged work (#459, #525, #528, #160, #186, #564); statuses and hours unchanged |
| 2026-10-10 | minor | Merged main: fmt fixed, Ukrainian catalog noted in M13, ready for real work 38% |
| 2026-10-10 | minor | Alpha gate added (5 core workflows, 4 failing); stage pre-alpha |
| 2026-10-10 | major | Created from the old ROADMAP's milestone table and current focus; milestones re-scored by depth; beta checklist added |
