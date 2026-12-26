# Regenerate from the repo root: uv run --with fonttools assets/generate-emoji-space.py
# The blank glyph reserves space for native emoji without changing the note's Unicode source.
from fontTools.fontBuilder import FontBuilder
from fontTools.pens.ttGlyphPen import TTGlyphPen
b = FontBuilder(1000, isTTF=True)
b.setupGlyphOrder(['.notdef', 'space'])
b.setupCharacterMap({i: 'space' for i in [*range(0x2000,0x3300),*range(0x1F000,0x1FC00),0x23,0x2A,*range(0x30,0x3A),0xA9,0xAE]})
b.setupGlyf({name: TTGlyphPen(None).glyph() for name in ['.notdef','space']})
b.setupHorizontalMetrics({name:(1000,0) for name in ['.notdef','space']})
b.setupHorizontalHeader(ascent=800,descent=-200)
b.setupNameTable({'familyName':'BoarNote Emoji Space','styleName':'Regular','uniqueFontIdentifier':'BoarNoteEmojiSpace','fullName':'BoarNote Emoji Space','psName':'BoarNoteEmojiSpace'})
b.setupOS2(sTypoAscender=800,sTypoDescender=-200,usWinAscent=800,usWinDescent=200)
b.setupPost()
b.setupMaxp()
b.save('assets/emoji-space.ttf')
