"""What both packs draw with."""
import re
from motifs import P, L, R, C, G, M, text, word, motif, put, cog


def grad(i, a, b, x2=0, y2=1):
    return f"<linearGradient id='{i}' x1='0' y1='0' x2='{x2}' y2='{y2}'><stop offset='0' stop-color='{a}'/><stop offset='1' stop-color='{b}'/></linearGradient>"


def span(i, a, b, y1=0, y2=32):
    """A gradient over a fixed height, so shapes drawn with it look like one piece."""
    return f"<linearGradient id='{i}' gradientUnits='userSpaceOnUse' x1='0' y1='{y1}' x2='0' y2='{y2}'><stop offset='0' stop-color='{a}'/><stop offset='1' stop-color='{b}'/></linearGradient>"


def svg(body, defs=''):
    s = f"<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 64 64'>{f'<defs>{defs}</defs>' if defs else ''}{body}</svg>"
    return re.sub(r'(\.\d*?)0+(?=[^\d])', lambda m: m[1] if m[1] != '.' else '', s)


def line(d, c='#b9c1cd', w=3):
    return f"<path d='{d}' stroke='{c}' stroke-width='{w}' stroke-linecap='round' stroke-linejoin='round' fill='none'/>"


def mix(a, b, t):
    x, y = (tuple(int(c[i:i + 2], 16) for i in (1, 3, 5)) for c in (a, b))
    return '#' + ''.join(f'{round(p + (q - p) * t):02x}' for p, q in zip(x, y))


lighter = lambda c, t=.3: mix(c, '#ffffff', t)
darker = lambda c, t=.25: mix(c, '#10131a', t)


def languages(path, prefix='code-'):
    """The rows of languages.txt or tools.txt by id."""
    out = {}
    for row in open(path, encoding='utf-8'):
        if row.strip() and not row.startswith('#'):
            letters, colour, endings = (p.strip() for p in row.split('|'))
            i = prefix + letters.lower().replace('+', 'p').replace('#', 'sharp')
            assert i not in out, i
            out[i] = (letters, colour, endings.split())
    return out


# four letters are too many for a small icon
SHORT = {'dart': 'dt', 'java': 'jv', 'scss': 'sc', 'less': 'ls', 'astr': 'as', 'c++': 'c+'}


def badges():
    """The topics of topics.txt, small and in white on the colour of their folder, for the corner of a file's icon."""
    from folders import COLOURS, HERE, table
    folders = table()
    for row in open(HERE + '/../topics.txt', encoding='utf-8'):
        if row.strip() and row[0] != '#':
            topic = row.split('|')[0].strip()
            c, m, _ = folders[topic]
            yield 'badge-' + topic, svg(f"<rect width='64' height='64' rx='17' fill='{COLOURS[c][1]}'/>" + put(m, 32, 32, 46, '#fff', COLOURS[c][1], '#ffffffb8'))
