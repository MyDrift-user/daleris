import os
from motifs import put, R
HERE = os.path.dirname(os.path.abspath(__file__))
# front from and to, back from and to
COLOURS = {
    'yellow': ('#ffd76e', '#f5b32e', '#eda520', '#d98c0c'), 'amber': ('#fbbf4c', '#e2921a', '#d5860f', '#b56c05'),
    'orange': ('#ff9f5f', '#e8692a', '#db5f20', '#b84a12'), 'red': ('#fb8078', '#d9433d', '#cb3a35', '#a62825'),
    'pink': ('#f98ab8', '#d9478a', '#cb3f80', '#a62c65'), 'violet': ('#b08cf5', '#7c51d8', '#7049c8', '#5835a6'),
    'indigo': ('#8d97f7', '#5560d8', '#4c56c8', '#383fa3'), 'blue': ('#6fadfa', '#2f73da', '#2a67c6', '#1c4fa0'),
    'sky': ('#66c6f5', '#2795d3', '#2187c1', '#126a9d'), 'teal': ('#58cdb8', '#1f9c8a', '#2a9d8c', '#167565'),
    'green': ('#74cf8d', '#319a55', '#2d8d4d', '#1e6e39'), 'brown': ('#cf9c6e', '#9c6840', '#8f5e38', '#704627'),
    'slate': ('#a0adbf', '#67768c', '#5f6d82', '#475366'),
}
PLACES = {'home': ('blue', 'home'), 'desktop': ('sky', 'desktop'), 'downloads': ('teal', 'download'), 'documents': ('indigo', 'document'), 'pictures': ('green', 'picture'), 'music': ('pink', 'note'), 'videos': ('violet', 'film')}


def table():
    out = {}
    for line in open(os.path.join(HERE, '..', 'folders.txt'), encoding='utf-8'):
        if line.strip() and not line.startswith('#'):
            i, colour, picture, names = (p.strip() for p in line.split('|'))
            assert i not in out, i
            out[i] = (colour, picture, [n.strip() for n in names.split(',')])
    return out


if __name__ == '__main__':
    import motifs
    seen = {}
    for i, (c, m, names) in table().items():
        assert c in COLOURS, (i, c)
        assert m in motifs.M or m[0] == '#', (i, m)
        for n in names:
            assert n == n.lower(), n
            if n in seen: print('twice:', n, seen[n], i)
            seen[n] = i
    print(len(table()), 'folder icons for', len(seen), 'names')
