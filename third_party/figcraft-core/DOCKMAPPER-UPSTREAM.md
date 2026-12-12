# FigCraft document extraction (P0)

Source: https://github.com/storytold/figcraft
Revision: 49f67aea67f2126983fb59cdf5a4783621e7ba9e
Scope: crates/geom, crates/color, crates/doc, crates/text, crates/pathops;
original sources and tests preserved. render_functions.rs contains the original
ts_path and to_rgba8 functions, with local imports only.
License: MIT OR Apache-2.0; original license files are retained.

The enclosing Cargo workspace is a DockMapper adaptation. It retains the original
package metadata and the selected crates' dependency requirements, excluding the
application, UI, engine, collaboration, plugin and media workspaces. The inherited
craft-font-catalog dependency is pinned to the original craft-libs revision with
default system-integration features disabled; system font bytes are loaded explicitly.
See provenance.json and render-functions-provenance.json
for byte-level SHA-256 receipts. Original selected crate manifests are unchanged.

This extraction is exercised by dock-mapper-capture-engine tests. Its document and
raster APIs are not yet connected to the desktop screenshot runtime. The separately
adapted interaction module is used by the existing default screenshot adapter, with
its source and changes recorded in docs/craft-drag-transactions.md. This does not establish the required
80% effective production reuse ratio. Unused modules cannot be counted to inflate it.
