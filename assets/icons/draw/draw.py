"""Draws the icon packs. Needs only Python: python3 assets/icons/draw/draw.py

Writes objects.svgs and sheets.svgs beside the tables: a line for each icon, its id, a tab and the SVG. Ids ending in
@small are the simpler drawings for up to 24 pixels."""
import objects
import sheets
from folders import HERE

for name, pack in (('objects', objects), ('sheets', sheets)):
    assert pack.I.keys() == objects.I.keys() and pack.SMALL.keys() <= pack.I.keys()
    lines = []
    for i in sorted(pack.I):
        lines.append(f'{i}\t{pack.I[i]}')
        if i in pack.SMALL:
            lines.append(f'{i}@small\t{pack.SMALL[i]}')
    with open(f'{HERE}/../{name}.svgs', 'w', encoding='utf-8', newline='\n') as f:
        f.write('\n'.join(lines) + '\n')
    print(name, len(pack.I), 'icons,', len(pack.SMALL), 'small ones')
