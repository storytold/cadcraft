# Finder thumbnails and Space-bar previews

`package.sh` puts two sandboxed Quick Look extensions in `CADCraft.app/Contents/PlugIns`. They draw
`.dwg` and `.dxf` files with CADCraft's own reader and renderer (`apps/cadcraft-quicklook`), without
opening the app.

- A drawing is opened as the app opens it, on the space it was saved on and with its external
  references and images. All of that space is shown, not only the saved view. Model space is drawn on
  the app's dark canvas, a layout on white. An empty model gives way to the first layout with
  something on it. When a few objects lie so far off that the model would be a speck, the rest of it
  is shown.
- A preview has a menu of the drawing's spaces, model space and the layouts, and can be zoomed into.
- A thumbnail is drawn for files up to 20 MB, because Finder asks for a whole folder's at once; a
  larger file keeps its icon. A preview is drawn for files up to 64 MB; a larger one says so.
- The sandbox lets the extensions read any file, because references, images and fonts can be in any
  folder (`entitlements.plist`). They can't write files or use the network. macOS may still keep
  them out of protected folders; what can't be read is left out.
- Previews need macOS 12 or later, thumbnails macOS 11.

macOS picks one extension per file type. If another app shows these files, choose between them in
System Settings ▸ General ▸ Login Items & Extensions ▸ Quick Look.

## Trying a build

```sh
packaging/macos/package.sh --arch aarch64
app=target/macos-package/CADCraft.app
/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister -f "$app"
pluginkit -a "$app"/Contents/PlugIns/*.appex
pluginkit -m -v -A -D | grep cadcraft   # both extensions, at this path
qlmanage -p examples/apartment.dxf      # the preview
```

Afterwards:

```sh
pluginkit -r "$app"/Contents/PlugIns/*.appex
/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister -u "$app"
```
