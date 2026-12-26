# Early development

Boar Note is in early development. Treat local notes, backups, and cloud data as test data until the maintainer explicitly changes this policy.

When changing a feature, data format, or protocol, implement the current design only. Do not add migrations, legacy readers or writers, compatibility shims, or fallbacks for earlier Boar Note versions.

Apply this rule especially to synchronization. Storage layouts, backup formats, provider assumptions, and sync protocols may change. Local notes and cloud backups may be reset and recreated when a change requires it.

# Icon and symbol legibility

Size each icon and symbol for its actual placement, with a recognizable silhouette, visible strokes, and sufficient contrast against the surrounding surface. Verify it at normal UI scale in both light and dark themes. Prefer drawn icons when a font glyph may be missing or visually ambiguous.
