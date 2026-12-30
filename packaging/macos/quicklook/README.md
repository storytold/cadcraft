# Finder thumbnails and Space-bar previews

`package.sh` puts two sandboxed Quick Look extensions in `CADCraft.app/Contents/PlugIns`. They draw
`.dwg` and `.dxf` files with CADCraft's own reader and renderer (`apps/cadcraft-quicklook`), without
opening the app.

- Model space is shown on the app's dark canvas, or, when the model is empty, the first layout with
  something on it, on white.
- A thumbnail is drawn for files up to 20 MB, because Finder asks for a whole folder's at once; a
  larger file keeps its icon. A preview is drawn for files up to 64 MB; a larger one says so.
- External references are left out: the sandbox opens only the file Quick Look hands over.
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

Afterwards, `pluginkit -r "$app"/Contents/PlugIns/*.appex` and `lsregister -u "$app"`.
