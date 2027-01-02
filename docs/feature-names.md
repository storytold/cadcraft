# Feature naming

ArtCraft apps use descriptive names for their own features. Product names used to describe compatibility, file formats, attribution or external software remain accurate.

## Naming map

Express Tools → Additional Tools. This is a descriptive naming cleanup, not a determination that the old phrase is a registered trademark.

**Room Label...** (`ROOMTAG`, 17 December 2026). Chief Architect / Home Designer, RoomSketcher and Archibus use room-label wording descriptively. Revit documentation uses “Tag a Room.” Web searches for “ROOM LABEL,” “ROOMLABEL” and “ROOM LABELS” surfaced no matches across indexed USPTO data, UK journal results, and references to EUIPO and WIPO. The official registers were not searched directly.

**Browse Layers...** (`LAYWALK`, 25 December 2026). It says what the window does in ordinary words, as **Isolate Layer** and **Freeze Layer** beside it do. A web search for “Browse Layers” together with “trademark” and “USPTO” surfaced no mark of these words. The official registers were not searched directly.

**Synchronize Viewports** (`VPSYNC`, 29 December 2026). It says what the command does in ordinary words. GstarCAD, progeCAD, CMS IntelliCAD and DWG FastView use the same words for the same function. A web search for the name together with “trademark” and “USPTO” surfaced no mark of these words. The official registers were not searched directly.

**Align Viewport to Points** (`ALIGNSPACE`, 29 December 2026). It says what the command does in ordinary words. nanoCAD's help speaks of aligning viewport objects, and the Montana Department of Transportation's CAD kit has a button “Align Viewport”. A web search for “Align Viewport” together with “trademark” and “USPTO” surfaced no mark of these words. The official registers were not searched directly.

**Number Text** (`TCOUNT`) and **Change Text Case** (`TCASE`, 24 December 2026). Both say what the command does in ordinary words. Microsoft Word, Adobe InDesign and Notepad++ use “change case” and “convert case” wording for the same function. A web search for the names together with “trademark” and “USPTO” surfaced no mark of these words. The official registers were not searched directly.

**Draw Frames Around Text** (`TCIRCLE`, 1 January 2027). It says what the command does in ordinary words: Microsoft Word, LibreOffice and Adobe InDesign speak of text frames. A web search for the name together with “trademark” and “USPTO” surfaced no mark of these words. The official registers were not searched directly.

**Mask Behind Text** (`TEXTMASK`) and **Remove Mask Behind Text** (`TEXTUNMASK`, 1 January 2027). Both say what the command does in ordinary words. “Text Mask” alone is left out: nanoCAD and another CAD program label their commands so. A web search for “Mask Behind Text” together with “trademark” and “USPTO” surfaced no mark of these words. The official registers were not searched directly.

**Rotate Text in Place** (`TORIENT`) and **Fit Text** (`TEXTFIT`, 24 December 2026). Both say what the command does in ordinary words. “Upright” is left out of the first: it is another company's feature name. BricsCAD, ZWCAD and nanoCAD use “fit” for text set between two points. A web search for the names together with “trademark” and “USPTO” surfaced no mark of these words. The official registers were not searched directly.

**Hyperlink** (`HYPERLINK`, 29 December 2026). The ordinary word for a link to a page or a file. BricsCAD and nanoCAD document a command of the same name for the same function, and word processors and browsers use the word the same way. **Open Hyperlink** (`HYPERLINK.OPEN`, 29 December 2026) is that word with the plain verb for following one.

**Paste Special...** (`PASTESPEC`, 29 December 2026). Microsoft Excel and Word, LibreOffice, Google Sheets and BricsCAD use the same words for choosing what the clipboard is pasted as. A web search for the name together with “trademark” and “USPTO” surfaced no mark of these words. The official registers were not searched directly.

## Compatibility boundary

Command IDs, aliases, prompts, drawing data, DXF/DWG identifiers and interoperability references are unchanged. No assets, attribution, dependencies or rendering behavior change.

## Localization and verification

Each shipped non-English interface catalog includes the new labels. Regression tests cover the labels and stable command identities.

## Regression coverage

The standard-library-only `display_names` integration tests scan production Rust string literals for the retired display names and preserve explicit compatibility exceptions. They also test identifier, comment and raw-string handling. These focused checks do not replace application or visual testing.
