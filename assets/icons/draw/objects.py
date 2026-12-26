"""Objects: every type is the thing it stands for, lit from above."""
from parts import *
from folders import COLOURS, HERE, PLACES, table

EDGE = '#a9b3c1'
WHITE = ('#ffffff', '#e7ebf1')
I, SMALL = {}, {}


def sheet(x=11, y=4, w=42, h=56, f=13, r=4.5):
    return (f"<path d='M{x + r} {y}H{x + w - f}L{x + w} {y + f}V{y + h - r}a{r} {r} 0 0 1-{r} {r}H{x + r}a{r} {r} 0 0 1-{r}-{r}V{y + r}a{r} {r} 0 0 1 {r}-{r}z' fill='url(#w)' stroke='{EDGE}' stroke-width='1.200'/>"
            f"<path d='M{x + w - f} {y}V{y + f - 3.5}a3.500 3.500 0 0 0 3.500 3.500H{x + w}z' fill='#cbd3de'/>", grad('w', *WHITE))


def paper(inner, defs=''):
    s, d = sheet()
    return svg(s + inner, d + defs)


def ribbon(letters, c):
    return paper(line('M18 13h15M18 20h27') + f"<path d='M5 33h47a4 4 0 0 1 4 4v13a4 4 0 0 1-4 4H9a4 4 0 0 1-4-4z' fill='url(#r)'/><path d='M5 33l6-5v5z' fill='{darker(c, .45)}'/>" + text(letters, 30.5, 43.5, 41, 13.5, '#fff'), grad('r', lighter(c, .12), darker(c, .12)))


def solid(name, c, size=56, hole='#fff', soft=None, cy=32):
    """A picture as an object of its own."""
    return svg(put(name, 32, cy, size, 'url(#a)', hole, 'url(#b)' if soft is None else soft), span('a', lighter(c, .22), darker(c, .14)) + span('b', lighter(c, .62), lighter(c, .3)))


def card(c, inner, small=False):
    w = 13 if small else 9
    return svg(f"<rect x='6' y='6' width='52' height='52' rx='7' fill='url(#k)'/><path d='M6 13a7 7 0 0 1 7-7h{w - 7}v52h-{w - 7}a7 7 0 0 1-7-7z' fill='{c}'/>" + ('' if small else "<path d='M16 7h35a6 6 0 0 1 6 6' fill='none' stroke='#fff' stroke-opacity='.22' stroke-width='1.300'/>") + inner, grad('k', '#4a5268', '#2f3544'))


def code(letters, c):
    return card(c, word(letters, 36.7, 41, 35, 34, lighter(c, .3))), card(c, word(SHORT.get(letters, letters), 38, 43.5, 38, 42, lighter(c, .4)), True)


def pictured(name, c, size=32):
    return card(c, put(name, 36.7, 32, size, lighter(c, .3), '#353c4c', lighter(c, .05))), card(c, put(name, 38.5, 32, 34, lighter(c, .4), '#353c4c', lighter(c, .15)), True)


def carton(c, name, tape=None):
    """A parcel with what's in it printed on the front."""
    tape = tape or '#f7e3bd'
    return svg(f"<path d='M12.500 8h39a4 4 0 0 1 3.600 2.200L60 21H4l4.900-10.800A4 4 0 0 1 12.500 8z' fill='{lighter(c, .3)}'/><path d='M4 21h56v31a5 5 0 0 1-5 5H9a5 5 0 0 1-5-5z' fill='url(#a)'/><path d='M27 8h10l1.500 13h-13z' fill='{tape}'/><path d='M25.500 21h13v7l-2.200-1.600-2.100 1.600-2.200-1.600-2.200 1.600-2.100-1.600-2.200 1.600z' fill='{darker(tape, .08)}'/><path d='M4.500 21.700h55' stroke='#fff' stroke-opacity='.35' stroke-width='1.400'/>" + (put(name, 32, 42.500, 22, '#fff', darker(c, .1), '#ffffffb3') if name else "<rect x='11' y='35' width='25' height='16' rx='2' fill='#fff' opacity='.94'/>" + line('M15.500 40.500h16M15.500 46h9', darker(c, .1), 2.600)), grad('a', lighter(c, .08), darker(c, .16)))


def pouch(c):
    teeth = ''.join(f"<rect x='{27 if i % 2 else 32}' y='{10 + i * 4}' width='5' height='2.800' rx='.8' fill='#f6e3b8'/>" for i in range(7))
    return svg(f"<path d='M8 15a5 5 0 0 1 5-5h38a5 5 0 0 1 5 5v36a7 7 0 0 1-7 7H15a7 7 0 0 1-7-7z' fill='url(#a)'/><path d='M8 15a5 5 0 0 1 5-5h38a5 5 0 0 1 5 5v2H8z' fill='{darker(c, .4)}' opacity='.5'/><rect x='25.500' y='10' width='13' height='30' fill='{darker(c, .5)}'/>{teeth}<rect x='26.500' y='36' width='11' height='15' rx='3.500' fill='url(#p)'/><rect x='30' y='43' width='4' height='5' rx='1.500' fill='#7d5a14'/><path d='M13.500 15v34M50.500 15v34' stroke='#fff' stroke-opacity='.3' stroke-width='1.400' stroke-dasharray='3 2.600' stroke-linecap='round'/>", grad('a', lighter(c, .12), darker(c, .14)) + grad('p', '#ffe08a', '#d9a02a')), \
        svg(f"<path d='M6 12a6 6 0 0 1 6-6h40a6 6 0 0 1 6 6v38a8 8 0 0 1-8 8H14a8 8 0 0 1-8-8z' fill='url(#a)'/><rect x='24' y='6' width='16' height='32' fill='{darker(c, .55)}'/>" + ''.join(f"<rect x='{25 if i % 2 else 32}' y='{8 + i * 7}' width='7' height='4.500' fill='#f6e3b8'/>" for i in range(4)) + "<rect x='24' y='35' width='16' height='17' rx='4' fill='#f6c750'/>", grad('a', lighter(c, .12), darker(c, .14)))


def screen(c, inner, bar='#eef2f8', dots=True):
    d = "<circle cx='11' cy='14' r='2.200' fill='#ff6b61'/><circle cx='18' cy='14' r='2.200' fill='#ffc247'/><circle cx='25' cy='14' r='2.200' fill='#4fce7b'/>" if dots else ''
    return svg(f"<rect x='4' y='8' width='56' height='48' rx='6' fill='url(#a)'/><path d='M4 14a6 6 0 0 1 6-6h44a6 6 0 0 1 6 6v6H4z' fill='{bar}'/>{d}{inner}", grad('a', lighter(c, .15), darker(c, .14)))


def record(c, inner):
    return svg("<circle cx='38' cy='32' r='22.500' fill='url(#v)'/><g fill='none' stroke='#fff' stroke-opacity='.16' stroke-width='1.200'><circle cx='38' cy='32' r='18.500'/><circle cx='38' cy='32' r='15'/><circle cx='38' cy='32' r='11.500'/></g><circle cx='38' cy='32' r='7.500' fill='#ffc857'/><circle cx='38' cy='32' r='2' fill='#20242d'/><rect x='4' y='8' width='34' height='48' rx='3.500' fill='url(#a)'/>" + inner + "<path d='M36.500 9.500v45' stroke='#000' stroke-opacity='.18' stroke-width='2'/>", grad('v', '#5a6276', '#2b303c') + grad('a', lighter(c, .15), darker(c, .1)))


def closed_book(c, name, letters=None):
    return svg(f"<path d='M14 4h36a4 4 0 0 1 4 4v46H16a6 6 0 0 0-6 3V8a4 4 0 0 1 4-4z' fill='url(#a)'/><path d='M16 50h38v7a3 3 0 0 1-3 3H16a5 5 0 0 1 0-10z' fill='{darker(c, .2)}'/><path d='M16 52.500h36v5H16a2.500 2.500 0 0 1 0-5z' fill='#f4f1e8'/><path d='M17.500 4v46' stroke='#000' stroke-opacity='.16' stroke-width='2.400'/>" + (text(letters, 36, 27, 28, 22, '#fff') if letters else put(name, 36, 27, 26, '#fff', c, '#ffffffb3')), grad('a', lighter(c, .16), darker(c, .1)))


def polaroid(extra='', tilt=-5):
    return (f"<g transform='rotate({tilt} 32 32)'><rect x='6' y='7' width='52' height='50' rx='3.500' fill='url(#w)' stroke='{EDGE}' stroke-width='1.200'/><rect x='11' y='12' width='42' height='33' rx='1.500' fill='url(#s)'/><circle cx='42.500' cy='21' r='4.500' fill='#fff3c4'/><path d='M11 39l11-13 9 10 6-6 16 12v3H11z' fill='url(#m)'/><path d='M11 41.500c8-3 14 1 21-1s13-1 21 1.500V45H11z' fill='#1f7f8f'/>{extra}</g>", grad('w', *WHITE) + grad('s', '#4da8f5', '#bfe6ff') + grad('m', '#3f9d6b', '#1f6d52'))


def monitor(c, inner, foot=True):
    return svg(("<path d='M27 47h10l2 9H25z' fill='#7d8797'/><rect x='18' y='54' width='28' height='4.500' rx='2.200' fill='#59616f'/>" if foot else '') + f"<rect x='3' y='7' width='58' height='41' rx='5' fill='#3a4152'/><rect x='7' y='11' width='50' height='33' rx='2' fill='url(#a)'/>{inner}", grad('a', lighter(c, .15), darker(c, .14)))


# ------------------------------------------------------------ folders and drives

def folder(colour, name=None):
    a, b, c, d = COLOURS[colour]
    defs = grad('b', c, d) + grad('f', a, b)
    back = "<path d='M4 16a5 5 0 0 1 5-5h14.500a5 5 0 0 1 3.500 1.500L31.500 17H55a5 5 0 0 1 5 5v14H4z' fill='url(#b)'/>"
    big = svg(back + f"<rect x='9' y='19.500' width='46' height='20' rx='2.500' fill='#fff'/><rect x='9' y='19.500' width='46' height='20' rx='2.500' fill='{c}' opacity='.18'/><path d='M4 28.500a4.500 4.500 0 0 1 4.500-4.500h47a4.500 4.500 0 0 1 4.500 4.500V50a5 5 0 0 1-5 5H9a5 5 0 0 1-5-5z' fill='url(#f)'/><path d='M5 29a4 4 0 0 1 4-4h46a4 4 0 0 1 4 4' fill='none' stroke='#fff' stroke-opacity='.5' stroke-width='1.400'/>" + (put(name, 32, 39.700, 23, '#fff', mix(a, b, .6), '#ffffffb8') if name else ''), defs)
    small = svg("<path d='M2 13a5 5 0 0 1 5-5h16a5 5 0 0 1 3.500 1.500L31 14h26a5 5 0 0 1 5 5v12H2z' fill='url(#b)'/><path d='M2 24a4.500 4.500 0 0 1 4.500-4.500h51A4.500 4.500 0 0 1 62 24v28a5 5 0 0 1-5 5H7a5 5 0 0 1-5-5z' fill='url(#f)'/>" + (put(name, 32, 38.300, 31, '#fff', b, '#ffffffb8') if name else ''), defs)
    return big, small


I['folder'], SMALL['folder'] = folder('yellow')
# the PC itself, not a folder: its screen with the case beside it
TOWER = lambda x, y, w, h: f"<rect x='{x}' y='{y}' width='{w}' height='{h}' rx='3.500' fill='url(#t)' stroke='#f3f5f8' stroke-width='1.600'/>"
I['place-pc'] = svg("<path d='M20 45h10l2 9H18z' fill='#7d8797'/><rect x='11' y='52' width='28' height='4.500' rx='2.200' fill='#59616f'/><rect x='2' y='9' width='49' height='37' rx='4.500' fill='#3a4152'/><rect x='5.500' y='12.500' width='42' height='30' rx='2' fill='url(#a)'/><path d='M5.500 32L25 12.500h13L8 42.500H7.500a2 2 0 0 1-2-2z' fill='#fff' opacity='.16'/>" + TOWER(42, 19, 20, 39) + line('M47 26.500h10M47 32h10', '#dfe4ec', 2.600) + "<circle cx='52' cy='49.500' r='3' fill='#56e39f'/>", grad('a', '#6fb4ff', '#2f73da') + grad('t', '#8b97aa', '#525b6a'))
SMALL['place-pc'] = svg("<path d='M18 46h14v10H18z' fill='#67768c'/><rect x='10' y='53' width='30' height='6' rx='3' fill='#59616f'/><rect x='1' y='7' width='52' height='41' rx='6' fill='#343b4b'/><rect x='7' y='13' width='40' height='29' rx='2' fill='url(#a)'/>" + TOWER(41, 18, 22, 42).replace("width='1.600'", "width='2.400'") + "<path d='M47 28h10' stroke='#fff' stroke-width='4.500' stroke-linecap='round'/><circle cx='52' cy='49' r='4' fill='#56e39f'/>", grad('a', '#6fb4ff', '#2f73da') + grad('t', '#8b97aa', '#525b6a'))
for k, (c, m) in PLACES.items():
    I['place-' + k], SMALL['place-' + k] = folder(c, m)
for k, (c, m, _) in table().items():
    I['folder-' + k], SMALL['folder-' + k] = folder(c, m)


def drive(front=('#7d8797', '#525b6a'), badge='', light='#56e39f'):
    return svg(f"<path d='M14.500 13h35a5 5 0 0 1 4.700 3.300L60 34H4l5.800-17.700A5 5 0 0 1 14.500 13z' fill='url(#t)' stroke='#a3adbb'/><rect x='4' y='32' width='56' height='19' rx='5' fill='url(#f)'/><path d='M8.500 33.200h47' stroke='#fff' stroke-opacity='.35' stroke-width='1.400' stroke-linecap='round'/><rect x='11' y='40' width='22' height='3.500' rx='1.700' fill='#1d222b' opacity='.55'/><circle cx='51.500' cy='41.700' r='3' fill='{light}'/>{badge}", grad('t', '#f3f5f8', '#bcc4d0') + grad('f', *front))


I['drive'] = drive()
I['drive-system'] = drive(badge=put('panes', 32, 22.500, 17, '#2f7fe0', '#fff'))
I['drive-network'] = svg("<path d='M32 44v8' stroke='#67768c' stroke-width='4.500'/><path d='M8 55h48' stroke='#1f9c8a' stroke-width='5' stroke-linecap='round'/><circle cx='32' cy='55' r='6' fill='#2fb8a4'/><path d='M14.500 7h35a5 5 0 0 1 4.700 3.300L60 28H4l5.800-17.700A5 5 0 0 1 14.500 7z' fill='url(#t)' stroke='#a3adbb'/><rect x='4' y='26' width='56' height='19' rx='5' fill='url(#f)'/><rect x='11' y='34' width='22' height='3.500' rx='1.700' fill='#1d222b' opacity='.55'/><circle cx='51.500' cy='35.700' r='3' fill='#56e39f'/>", grad('t', '#f3f5f8', '#bcc4d0') + grad('f', '#7d8797', '#525b6a'))
I['drive-usb'] = svg("<rect x='22' y='3' width='20' height='17' rx='2' fill='url(#m)'/><rect x='26' y='8' width='4' height='5' rx='.8' fill='#59616f'/><rect x='34' y='8' width='4' height='5' rx='.8' fill='#59616f'/><rect x='16' y='18' width='32' height='43' rx='7' fill='url(#a)'/><rect x='21' y='25' width='22' height='18' rx='3' fill='#fff' opacity='.92'/><circle cx='32' cy='52' r='3' fill='#ffd9bd'/>", grad('m', '#e4e8ee', '#aab3c0') + grad('a', '#ff9f5f', '#dc5f22'))
RAINBOW = "<linearGradient id='c' x1='0' y1='0' x2='1' y2='1'><stop offset='0' stop-color='#8fd3ff'/><stop offset='.35' stop-color='#d7b7ff'/><stop offset='.65' stop-color='#ffd0a1'/><stop offset='1' stop-color='#9be8c5'/></linearGradient>"
DISC = "<circle cx='32' cy='32' r='28' fill='url(#c)' stroke='#a3adbb'/><circle cx='32' cy='32' r='23.500' fill='none' stroke='#fff' stroke-opacity='.5' stroke-width='1.200'/><circle cx='32' cy='32' r='10' fill='#f3f5f8' stroke='#a3adbb'/><circle cx='32' cy='32' r='4' fill='#59616f'/>"
I['drive-optical'] = svg(DISC, RAINBOW)
I['drive-ram'] = svg("<rect x='4' y='17' width='56' height='28' rx='4' fill='url(#a)'/>" + ''.join(f"<rect x='{x}' y='23' width='10' height='14' rx='1.500' fill='#26303a'/>" for x in (10, 27, 44)) + ''.join(f"<rect x='{8 + i * 7}' y='45' width='4.500' height='7' fill='#e9b83a'/>" for i in range(7)), grad('a', '#4cc07a', '#207a45'))
CLOUD_AT = "<path d='M50 50H17a14 14 0 0 1-2.800-27.700A18 18 0 0 1 48.700 23.300 13.500 13.500 0 0 1 50 50z' fill='url(#a)'/><path d='M14.500 23.500A17 17 0 0 1 47.500 24' fill='none' stroke='#fff' stroke-opacity='.45' stroke-width='1.600' stroke-linecap='round'/>"
for k, a, b in (('other', '#8ccbff', '#2f7fd6'), ('google', '#9adf93', '#2f9e4d'), ('dropbox', '#6aaeff', '#0b5ee8'), ('icloud', '#f4f6fa', '#b0b9c8')):
    I['cloud-' + k] = svg(CLOUD_AT, grad('a', a, b))

# ------------------------------------------------------------ documents

def written(c):
    pen = lambda x: f"<g transform='rotate(45 44 44)'><rect x='39.500' y='20' width='9.500' height='31' rx='2.500' fill='url(#p)'/><rect x='39.500' y='26' width='9.500' height='3' fill='{darker(c, .3)}'/><path d='M39.500 51h9.500l-4.750 10z' fill='#f6d3a4'/><path d='M42.600 57.500h3.300L44.250 61z' fill='#22324f'/></g>"
    d = grad('p', darker(c, .1), lighter(c, .3), 1, 0)
    return paper(f"<path d='M18.500 15h14' stroke='{c}' stroke-width='4.500' stroke-linecap='round'/>" + line('M18 25h27M18 32h27M18 39h15M18 46h10') + pen(0), d), \
        paper(f"<path d='M19 17h12M19 28h22M19 39h12' stroke='{c}' stroke-width='5.500' stroke-linecap='round'/>" + pen(0), d)


I['word'], SMALL['word'] = written('#2f6fe0')
I['pages'], SMALL['pages'] = written('#f08a2c')
I['richtext'], SMALL['richtext'] = written('#2aa08f')
I['pdf'] = ribbon('PDF', '#df3b31')
SMALL['pdf'] = svg(f"<path d='M14 3h24l15 15v43H14a5 5 0 0 1-5-5V8a5 5 0 0 1 5-5z' fill='#f3f5f8' stroke='{EDGE}' stroke-width='2'/><path d='M38 3l15 15H41a3 3 0 0 1-3-3z' fill='#b9c3d0'/><rect x='2' y='26' width='60' height='28' rx='4' fill='#dc3a30'/>" + text('PDF', 32, 40, 52, 18, '#fff'))
I['print'] = svg(f"<rect x='15' y='4' width='34' height='20' rx='2.500' fill='url(#w)' stroke='{EDGE}'/><path d='M10 18h44a6 6 0 0 1 6 6v17a5 5 0 0 1-5 5H9a5 5 0 0 1-5-5V24a6 6 0 0 1 6-6z' fill='url(#a)'/><rect x='11' y='35' width='42' height='5' rx='2.500' fill='#2b303c'/><path d='M15 37.500h34V57a3 3 0 0 1-3 3H18a3 3 0 0 1-3-3z' fill='url(#w)' stroke='{EDGE}'/>" + line('M22 46h20M22 53h12') + "<circle cx='51' cy='26' r='2.600' fill='#56e39f'/>", grad('w', *WHITE) + grad('a', '#8b97aa', '#59657a'))
I['text'] = svg(f"<rect x='10' y='8' width='44' height='53' rx='4.500' fill='url(#w)' stroke='{EDGE}' stroke-width='1.200'/><path d='M10 12.500A4.500 4.500 0 0 1 14.500 8h35a4.500 4.500 0 0 1 4.500 4.500V18H10z' fill='url(#a)'/><g stroke='#4a5262' stroke-width='3' stroke-linecap='round'><path d='M18 4v8M27.300 4v8M36.700 4v8M46 4v8'/></g>" + line('M17.500 27h29M17.500 35h29M17.500 43h29M17.500 51h16', '#a9b3c1'), grad('w', *WHITE) + grad('a', '#a3adbc', '#7c8797'))
SMALL['text'] = svg(f"<rect x='8' y='6' width='48' height='55' rx='5' fill='#f4f6f9' stroke='{EDGE}' stroke-width='2'/><path d='M8 11a5 5 0 0 1 5-5h38a5 5 0 0 1 5 5v9H8z' fill='#7f8b9d'/>" + line('M18 30h28M18 40h28M18 50h16', '#8f9bad', 5))
I['log'] = svg(f"<path d='M17 6h36a5 5 0 0 1 5 5v5H48v36a7 7 0 0 1-7 7H12a7 7 0 0 1-7-7v-3h7V11a5 5 0 0 1 5-5z' fill='url(#w)' stroke='{EDGE}' stroke-width='1.200'/><path d='M48 16V11a5 5 0 0 1 10 0v5z' fill='#b9c3d0'/><path d='M5 49h29v3a7 7 0 0 0 7 7H12a7 7 0 0 1-7-7z' fill='#c9d1dc'/>" + "<circle cx='20.500' cy='17' r='2.400' fill='#35b06b'/><circle cx='20.500' cy='26' r='2.400' fill='#35b06b'/><circle cx='20.500' cy='35' r='2.400' fill='#f0a52c'/><circle cx='20.500' cy='43.500' r='2.400' fill='#e0483f'/>" + line('M27 17h14M27 26h14M27 35h14M27 43.500h9'), grad('w', *WHITE))
I['markdown'], SMALL['markdown'] = pictured('markdown', '#5b9cf0', 34)
I['latex'] = paper(put('formula', 32, 37, 32, '#1f9c8a', '#fff') + line('M18 13h14'))
I['ebook'] = closed_book('#239a8a', 'book')
I['comic'] = closed_book('#e8503f', 'speech')
I['notebook'] = svg("<rect x='11' y='5' width='46' height='54' rx='5' fill='url(#a)'/><path d='M20 5h4v54h-4z' fill='#000' opacity='.16'/><rect x='29' y='13' width='22' height='16' rx='2.500' fill='#fff'/>" + line('M33 19h14M33 24h8', '#e8792f', 2.600) + "<path d='M35 36.500v12.500l11-6.250z' fill='#fff'/>" + line('M7 15h9M7 26h9M7 38h9M7 49h9', '#59616f', 3.400), grad('a', '#ff9f5f', '#dc5f22'))
I['onenote'] = svg("<rect x='50' y='12' width='9' height='11' rx='2' fill='#f0a52c'/><rect x='50' y='26' width='9' height='11' rx='2' fill='#35b0d0'/><rect x='50' y='40' width='9' height='11' rx='2' fill='#e0569a'/><rect x='8' y='5' width='46' height='54' rx='5' fill='url(#a)'/><path d='M17 5h4v54h-4z' fill='#000' opacity='.16'/>" + text('N', 37, 32, 24, 24, '#fff'), grad('a', '#a873e8', '#6c3bb5'))

# ------------------------------------------------------------ tables, slides, data

def table_of(c, cells=True):
    pale = lighter(c, .78)
    return svg(f"<rect x='5' y='8' width='54' height='48' rx='5' fill='url(#w)' stroke='{lighter(c, .45)}' stroke-width='1.200'/><path d='M5 13a5 5 0 0 1 5-5h44a5 5 0 0 1 5 5v8H5z' fill='url(#a)'/><path d='M5 21h13v35h-8a5 5 0 0 1-5-5z' fill='{pale}'/><path d='M18 21v35M31.700 21v35M45.300 21v35M5 32.500h54M5 44.200h54' stroke='{lighter(c, .62)}' stroke-width='1.600'/>" + (f"<rect x='31.700' y='32.500' width='13.600' height='11.700' fill='{lighter(c, .12)}'/><rect x='31' y='31.800' width='15' height='13.100' rx='1' fill='none' stroke='{darker(c, .3)}' stroke-width='2.400'/>" if cells else '') + "<path d='M11 14.500h8M24.500 14.500h2M37.500 14.500h2M51 14.500h2' stroke='#fff' stroke-width='3' stroke-linecap='round'/>", grad('w', '#fff', '#eef3f0') + grad('a', lighter(c, .12), darker(c, .1))), \
        svg(f"<rect x='3' y='6' width='58' height='52' rx='6' fill='#f7faf8' stroke='{darker(c, .1)}' stroke-width='3'/><path d='M3 12a6 6 0 0 1 6-6h46a6 6 0 0 1 6 6v10H3z' fill='{c}'/><path d='M22 22v35M42 22v35M4 40h56' stroke='{c}' stroke-width='3.500'/>" + (f"<path d='M42 40h18v12a5 5 0 0 1-5 5H42z' fill='{lighter(c, .25)}'/>" if cells else ''))


I['excel'], SMALL['excel'] = table_of('#23985a')
I['csv'], SMALL['csv'] = table_of('#7c8a9e', False)
I['powerpoint'] = svg("<path d='M32 46v6M32 50L19 61M32 50l13 11' stroke='#6d7686' stroke-width='3.600' stroke-linecap='round'/><rect x='7' y='9' width='50' height='36' fill='url(#w)' stroke='#aab3c1' stroke-width='1.200'/><rect x='3' y='5' width='58' height='6.500' rx='3.200' fill='url(#b)'/><rect x='5' y='43' width='54' height='4.500' rx='2.200' fill='#59616f'/><path d='M24.500 17.500a10 10 0 1 0 10 10h-10z' fill='url(#a)'/><path d='M28 14.500a10 10 0 0 1 10 10H28z' fill='#ffb27a'/>" + line('M43 21h8M43 27.500h8M43 34h5'), grad('w', '#fff', '#eceff4') + grad('b', '#8b95a5', '#59616f') + grad('a', '#ff8a3d', '#dc5614'))
SMALL['powerpoint'] = svg("<path d='M32 46v8M32 50L19 62M32 50l13 12' stroke='#6d7686' stroke-width='5' stroke-linecap='round'/><rect x='5' y='7' width='54' height='41' rx='2' fill='#f7f8fa' stroke='#8792a3' stroke-width='3'/><rect x='1' y='3' width='62' height='8' rx='4' fill='#6d7788'/><path d='M30 15a15 15 0 1 0 15 15H30z' fill='#ec6a22'/><path d='M34 12.500a14 14 0 0 1 14 14H34z' fill='#ffb27a'/>")


def cylinder(c, extra=''):
    return svg(f"<path d='M8 14v36c0 5.500 10.700 10 24 10s24-4.500 24-10V14z' fill='url(#a)'/><ellipse cx='32' cy='14' rx='24' ry='10' fill='{lighter(c, .5)}'/><path d='M8 26c0 5.500 10.700 10 24 10s24-4.500 24-10M8 38c0 5.500 10.700 10 24 10s24-4.500 24-10' fill='none' stroke='#fff' stroke-opacity='.6' stroke-width='2.600'/>{extra}", grad('a', lighter(c, .25), darker(c, .12), 1, 0))


I['database'] = cylinder('#e0a02a')
I['access'] = cylinder('#b83a55', f"<circle cx='46' cy='46' r='15' fill='#fff'/>" + put('key', 46, 46, 21, '#b83a55', '#fff'))
I['columns'] = svg(f"<rect x='5' y='6' width='54' height='52' rx='6' fill='url(#a)'/>" + ''.join(f"<rect x='{x}' y='{y}' width='11' height='7.500' rx='1.600' fill='#fff' opacity='{o}'/>" for x, o in ((11, 1), (26.500, .8), (42, .6)) for y in (13, 23.500, 34, 44.500)), grad('a', '#4cc5b2', '#1a8577'))
I['diagram'] = paper(put('diagram', 32, 37, 34, '#5a62d6', '#fff'))
I['project'] = svg(f"<rect x='5' y='7' width='54' height='50' rx='5' fill='url(#w)' stroke='{EDGE}' stroke-width='1.200'/><path d='M5 12a5 5 0 0 1 5-5h44a5 5 0 0 1 5 5v5H5z' fill='#67768c'/><path d='M23 17v40M41 17v40' stroke='#d5dbe4' stroke-width='1.600'/>" + line('M13 26h14', '#2f8fe0', 6) + line('M22 37h18', '#f0922c', 6) + line('M36 48h15', '#35b06b', 6), grad('w', *WHITE))

# ------------------------------------------------------------ mail, calendar, people

I['mail'] = svg("<rect x='4' y='12' width='56' height='41' rx='5' fill='url(#a)'/><path d='M6 50.500l20-18.500h12l20 18.500a5 5 0 0 1-3 2.500H9a5 5 0 0 1-3-2.500z' fill='#fff' opacity='.28'/><path d='M4.800 14.500A5 5 0 0 1 9 12h46a5 5 0 0 1 4.200 2.500L36 34.500a6 6 0 0 1-8 0z' fill='#d6e8ff'/><path d='M4.800 14.500L28 34.500a6 6 0 0 0 8 0l23.200-20' fill='none' stroke='#2a67c6' stroke-width='1.800'/>", grad('a', '#7fb6fb', '#2f73da'))
I['mailbox'] = svg(f"<rect x='13' y='6' width='38' height='30' rx='3' fill='url(#w)' stroke='{EDGE}'/>" + line('M20 14h24M20 21h24M20 28h14') + "<path d='M4 34h15c1 5 6 8 13 8s12-3 13-8h15v18a6 6 0 0 1-6 6H10a6 6 0 0 1-6-6z' fill='url(#a)'/>", grad('w', *WHITE) + grad('a', '#6fadfa', '#2f73da'))
I['calendar'] = svg(f"<rect x='6' y='9' width='52' height='50' rx='6' fill='url(#w)' stroke='{EDGE}' stroke-width='1.200'/><path d='M6 15a6 6 0 0 1 6-6h40a6 6 0 0 1 6 6v9H6z' fill='url(#a)'/>" + line('M20 5v9M44 5v9', '#59616f', 4) + ''.join(f"<rect x='{x}' y='{y}' width='7' height='7' rx='1.500' fill='{'#e0483f' if (x, y) == (34.5, 41) else '#c3cbd7'}'/>" for y in (30, 41) for x in (12.5, 23.5, 34.5, 45)) + "<rect x='12.500' y='52' width='18' height='3' rx='1.500' fill='#dfe4eb'/>", grad('w', *WHITE) + grad('a', '#fb7068', '#d23a33'))
I['contact'] = svg(f"<rect x='4' y='11' width='56' height='43' rx='5' fill='url(#w)' stroke='{EDGE}' stroke-width='1.200'/>" + put('person', 21, 31, 22, 'url(#a)', '#fff') + line('M38 24h14M38 32h14M38 40h8') + "<path d='M4 49h56a5 5 0 0 1-5 5H9a5 5 0 0 1-5-5z' fill='#2f73da'/>", grad('w', *WHITE) + span('a', '#6fadfa', '#2f73da'))

# ------------------------------------------------------------ pictures and design

I['photo'] = svg(*polaroid())
SMALL['photo'] = svg(f"<rect x='3' y='6' width='58' height='52' rx='5' fill='#fff' stroke='#8d99aa' stroke-width='3'/><rect x='9' y='12' width='46' height='40' rx='1.500' fill='url(#s)'/><circle cx='43' cy='22' r='5.500' fill='#fff3c4'/><path d='M9 44l14-17 11 12 6-6 15 13v6H9z' fill='#2c8a60'/>", grad('s', '#4da8f5', '#bfe6ff'))
a, d = polaroid("<circle cx='32' cy='28.500' r='11' fill='#20242d' opacity='.72'/><path d='M28.500 22v13l10.500-6.500z' fill='#fff'/>", -3)
I['gif'] = svg(f"<rect x='10' y='9' width='50' height='48' rx='3.500' fill='#dfe5ed' stroke='{EDGE}' stroke-width='1.200' transform='rotate(7 32 32)'/>" + a, d)
I['rawphoto'] = svg("<path d='M22 11h20l5 7h8a6 6 0 0 1 6 6v25a6 6 0 0 1-6 6H9a6 6 0 0 1-6-6V24a6 6 0 0 1 6-6h8z' fill='url(#a)'/><rect x='3' y='26' width='58' height='18' fill='#262b36' opacity='.55'/><circle cx='32' cy='36' r='15.500' fill='#d9dfe8'/><circle cx='32' cy='36' r='12' fill='#262b36'/><circle cx='32' cy='36' r='8' fill='url(#l)'/><circle cx='29' cy='33' r='2.500' fill='#fff' opacity='.85'/><circle cx='53' cy='23' r='2' fill='#ff6b61'/>", grad('a', '#7c889c', '#454e60') + grad('l', '#8cc6ff', '#3a4fb8'))
I['cursor'] = svg("<rect x='4' y='4' width='44' height='44' rx='10' fill='url(#a)'/>" + put('star', 25, 25, 27, '#fff', '#fff') + "<path d='M31 27l27 16-12 3 7 11.500-6.500 3.500-6.500-12L31 57z' fill='#fff' stroke='#2b303c' stroke-width='3' stroke-linejoin='round'/>", grad('a', '#6fadfa', '#5560d8'))
I['texture'] = svg("<circle cx='32' cy='32' r='27' fill='url(#a)'/><path d='M32 5a27 27 0 0 0-27 27h13c0-11 5-20 14-27zM32 5c9 7 14 16 14 27h13A27 27 0 0 0 32 5zM18 32c0 11 5 20 14 27V32zM46 32H32V5c9 7 14 16 14 27z' fill='#20242d' opacity='.34'/><ellipse cx='23' cy='17' rx='8' ry='5' fill='#fff' opacity='.55' transform='rotate(-35 23 17)'/>", grad('a', '#c5a4ff', '#5f3bc0'))
I['vector'] = svg(f"<rect x='8' y='8' width='48' height='48' rx='4' fill='url(#w)' stroke='{EDGE}' stroke-width='1.200'/><path d='M14 50C16 28 28 16 50 14v36z' fill='#ffb884'/><path d='M14 50C16 28 28 16 50 14' fill='none' stroke='#e8692a' stroke-width='3.600'/><path d='M22 14h28M50 14v24' stroke='#59616f' stroke-width='1.800'/><g fill='#fff' stroke='#e8692a' stroke-width='3'><rect x='9' y='45' width='9' height='9' rx='1.500'/><rect x='45.500' y='9.500' width='9' height='9' rx='1.500'/></g><circle cx='21' cy='14' r='3.300' fill='#59616f'/><circle cx='50' cy='39' r='3.300' fill='#59616f'/>", grad('w', *WHITE))
I['layered'] = svg("<path d='M32 30l28 14-28 14L4 44z' fill='#2f73da'/><path d='M32 20l28 14-28 14L4 34z' fill='#fff' opacity='.9'/><path d='M32 19l28 14-28 14L4 33z' fill='#9a6cf0'/><path d='M32 7l28 14-28 14L4 21z' fill='#fff' opacity='.9'/><path d='M32 6l28 14-28 14L4 20z' fill='url(#a)'/>", grad('a', '#ff9dc6', '#e0559a'))
I['drawing'] = svg("<path d='M32 3l15 27-7 17H24l-7-17z' fill='url(#a)'/><path d='M32 3v25' stroke='#7a3410' stroke-width='3'/><circle cx='32' cy='30' r='5' fill='#7a3410'/><rect x='21' y='49' width='22' height='11' rx='3' fill='url(#b)'/>", grad('a', '#ffc08a', '#ec7a26') + grad('b', '#7c889c', '#454e60'))
I['pagelayout'] = paper("<rect x='17' y='22' width='14' height='15' rx='1.500' fill='#e0569a'/><path d='M18 13h15' stroke='#e0569a' stroke-width='4.500' stroke-linecap='round'/>" + line('M36 24h10M36 30h10M36 36h10M18.500 43h11M18.500 49h11M36 43h10M36 49h7', w=2.600))
I['uidesign'] = svg("<rect x='14' y='3' width='36' height='58' rx='7' fill='#3a4152'/><rect x='18' y='8' width='28' height='48' rx='3' fill='#f5f7fa'/><rect x='21' y='11' width='22' height='13' rx='2.500' fill='#9a6cf0'/><circle cx='26' cy='33' r='5' fill='#ff7a59'/><rect x='34' y='28' width='9' height='10' rx='2.500' fill='#35c08a'/><rect x='21' y='42' width='22' height='4' rx='2' fill='#c3cbd7'/><rect x='21' y='49' width='13' height='4' rx='2' fill='#2f8fe0'/>")
I['palette'] = svg("<path d='M32 5C15.500 5 4 16.500 4 32s11.500 27 27 27c5.500 0 7-4.500 4.300-8-3-4-.5-8.500 5-8.500H50c6 0 10-4 10-10C60 17 48 5 32 5z' fill='url(#a)'/><circle cx='17' cy='33' r='5' fill='#e0483f'/><circle cx='24.500' cy='19' r='5' fill='#f0b52c'/><circle cx='39.500' cy='17' r='5' fill='#35b06b'/><circle cx='50' cy='28' r='5' fill='#2f8fe0'/>", grad('a', '#e8bf90', '#b98350'))

# ------------------------------------------------------------ sound and video

NOTE = "<path d='M27 19v18.500a4.800 4.800 0 1 1-3.600-4.600V25l-8 2v14.500a4.800 4.800 0 1 1-3.600-4.600V22.500z' fill='#fff'/>"
I['music'] = record('#ee4f8e', NOTE)
I['lossless'] = record('#7c51d8', put('wave', 20, 32, 25, '#fff', '#fff'))
SMALL['music'] = record('#ee4f8e', "<path d='M31 14v25a6.500 6.500 0 1 1-5-6.300V23l-9 2.300V44a6.500 6.500 0 1 1-5-6.300V19z' fill='#fff'/>")
I['audiobook'] = svg("<rect x='15' y='20' width='34' height='40' rx='4' fill='url(#a)'/><path d='M21.500 20v40' stroke='#000' stroke-opacity='.16' stroke-width='2.400'/>" + line('M29 32h13M29 39h13M29 46h8', '#fff', 3) + "<path d='M8 36v-8a24 24 0 0 1 48 0v8' fill='none' stroke='#3a4152' stroke-width='5'/><rect x='3' y='31' width='11' height='18' rx='4.500' fill='#59657a'/><rect x='50' y='31' width='11' height='18' rx='4.500' fill='#59657a'/>", grad('a', '#ff9f5f', '#dc5f22'))
I['midi'] = svg("<rect x='4' y='10' width='56' height='44' rx='5' fill='url(#a)'/><rect x='8' y='22' width='48' height='28' rx='1.500' fill='#fff'/><path d='M17.600 22v28M27.200 22v28M36.800 22v28M46.400 22v28' stroke='#a9b3c1' stroke-width='1.600'/>" + ''.join(f"<rect x='{x}' y='22' width='6.500' height='16.500' rx='1' fill='#262b36'/>" for x in (14.3, 23.9, 43.1)) + "<circle cx='12' cy='16' r='2' fill='#ff6b61'/><rect x='17' y='14.500' width='14' height='3' rx='1.500' fill='#fff' opacity='.6'/>", grad('a', '#59627a', '#323848'))
I['playlist'] = svg("<rect x='5' y='5' width='54' height='54' rx='10' fill='url(#a)'/>" + put('playlist', 32, 32, 38, '#fff', '#fff'), grad('a', '#ff8fb8', '#d63c7e'))
I['musicproject'] = svg("<rect x='5' y='6' width='54' height='52' rx='7' fill='url(#a)'/>" + line('M17 15v34M32 15v34M47 15v34', '#1d222b', 3.600) + ''.join(f"<rect x='{x}' y='{y}' width='13' height='9' rx='2.500' fill='{c}'/><path d='M{x + 2.5} {y + 4.5}h8' stroke='#fff' stroke-opacity='.8' stroke-width='1.600'/>" for x, y, c in ((10.5, 32, '#ff5d8f'), (25.5, 17, '#ffb52e'), (40.5, 26, '#3cc7a8'))), grad('a', '#59627a', '#323848'))
I['video'] = svg("<rect x='5' y='23' width='54' height='34' rx='4.500' fill='url(#a)'/><g transform='rotate(-9 7 22)'><rect x='5' y='11.500' width='54' height='11' rx='2.500' fill='#f4f6f9' stroke='#8d99aa' stroke-width='.8'/><path d='M10 11.500h9l-6 11H5v-2zM28 11.500h9l-6 11h-9zM46 11.500h9l-6 11h-9z' fill='#323848'/></g><path d='M5 23h54v5H5z' fill='#f4f6f9'/><path d='M9 23h9l-3 5H6zM27 23h9l-3 5h-9zM45 23h9l-3 5h-9z' fill='#323848'/><path d='M27 35.500v13.400a1.500 1.500 0 0 0 2.300 1.300l10.600-6.700a1.500 1.500 0 0 0 0-2.600l-10.600-6.700a1.500 1.500 0 0 0-2.300 1.300z' fill='#ff5d6c'/>", grad('a', '#59627a', '#323848'))
SMALL['video'] = svg("<rect x='3' y='21' width='58' height='39' rx='5' fill='url(#a)'/><g transform='rotate(-8 5 20)'><rect x='3' y='8' width='58' height='13' rx='2.500' fill='#eef1f5'/><path d='M8 8h12l-7 13H3v-4zM32 8h12l-7 13H25z' fill='#323848'/></g><path d='M25 29v23l19-11.500z' fill='#ff5d6c'/>", grad('a', '#59627a', '#323848'))
I['subtitles'] = monitor('#59627a', "<path d='M7 13a2 2 0 0 1 2-2h46a2 2 0 0 1 2 2v14L44 20 30 32l-9-7L7 34z' fill='#fff' opacity='.12'/><rect x='13' y='30' width='38' height='10' rx='2.500' fill='#ffd45e'/>" + line('M18 35h11M34 35h12', '#3a4152', 3))
I['videoproject'] = monitor('#3a4663', "<rect x='11' y='16' width='22' height='6.500' rx='2' fill='#9a6cf0'/><rect x='20' y='25' width='32' height='6.500' rx='2' fill='#35b0d0'/><rect x='13' y='34' width='19' height='6.500' rx='2' fill='#f0a52c'/><path d='M38 12v31' stroke='#ff5d6c' stroke-width='2.600'/><path d='M34 11h8l-4 5z' fill='#ff5d6c'/>")

# ------------------------------------------------------------ archives, disks, programs

for k, c in (('zip', '#c4844a'), ('7z', '#2a9d8c'), ('rar', '#8656cf'), ('tar', '#8f5e38'), ('gz', '#e37431'), ('bz', '#d8453f'), ('xz', '#b03a5e'), ('zst', '#2f73da'), ('lz', '#3c9c4c'), ('cab', '#67768c')):
    I[k], SMALL[k] = pouch(c)
I['discimage'] = svg(DISC, RAINBOW)
I['virtualdisk'] = svg("<rect x='4' y='5' width='56' height='16' rx='4' fill='url(#a)'/><rect x='4' y='24' width='56' height='16' rx='4' fill='url(#a)'/><rect x='4' y='43' width='56' height='16' rx='4' fill='url(#b)'/>" + line('M12 13h18M12 32h18M12 51h18', '#fff', 3).replace("fill='none'", "fill='none' opacity='.55'") + "<circle cx='51' cy='13' r='2.800' fill='#56e39f'/><circle cx='51' cy='32' r='2.800' fill='#56e39f'/><circle cx='51' cy='51' r='2.800' fill='#ffd45e'/>", grad('a', '#8b97aa', '#59657a') + grad('b', '#6fadfa', '#2f73da'))
I['program'] = screen('#3b7af0', "<rect x='12' y='27' width='17' height='21' rx='3' fill='#fff' opacity='.95'/>" + line('M36 30h16M36 37.500h16M36 45h9', '#fff', 3.600).replace("fill='none'", "fill='none' opacity='.8'"))
SMALL['program'] = svg("<rect x='2' y='6' width='60' height='52' rx='7' fill='url(#a)'/><path d='M2 13a7 7 0 0 1 7-7h46a7 7 0 0 1 7 7v8H2z' fill='#e3eaf5'/><rect x='10' y='28' width='20' height='22' rx='3' fill='#fff'/><path d='M38 32h15M38 45h10' stroke='#fff' stroke-width='6' stroke-linecap='round'/>", grad('a', '#5aa2ff', '#2257d6'))
I['installer'] = carton('#3f82e0', 'panes')
I['linuxpackage'] = carton('#d08a3c', 'penguin')
I['macpackage'] = carton('#7f8b9f', 'apple')
I['androidpackage'] = carton('#45a862', 'droid')
I['package'] = carton('#c08a52', 'code')
# any other package: a parcel that doesn't say what's in it, only an address label
I['pack'] = carton('#c08a52', None)
I['textpack'] = carton('#4a86dc', 'markdown')
I['extension'] = solid('puzzle', '#35a68f')
I['library'] = svg(cog(25, 26, 23, 'url(#a)', '#eef1f5', 9) + cog(47, 47, 15, 'url(#b)', '#eef1f5', 8), span('a', '#a9b4c4', '#5f6d82', 2, 50) + span('b', '#7fb6fb', '#2f73da', 32, 62))
I['compiled'] = svg(line('M22 5v54M32 5v54M42 5v54M5 22h54M5 32h54M5 42h54', '#d9a93a', 3.600) + "<rect x='12' y='12' width='40' height='40' rx='5' fill='url(#a)'/><rect x='21' y='21' width='22' height='22' rx='2.500' fill='none' stroke='#fff' stroke-opacity='.28' stroke-width='1.600'/><circle cx='18.500' cy='18.500' r='2' fill='#fff' opacity='.6'/>" + text('01', 32, 32, 15, 11, '#9fe8c0'), grad('a', '#59627a', '#2f3544'))
I['binary'], SMALL['binary'] = pictured('binary', '#9aa7ba', 34)
I['script'] = screen('#3a4152', line('M14 29l8.500 7.500L14 44M29 45.500h13', '#5fe39a', 4.600), '#dfe4ec')
SMALL['script'] = svg("<rect x='2' y='6' width='60' height='52' rx='7' fill='#343b4b'/><path d='M2 13a7 7 0 0 1 7-7h46a7 7 0 0 1 7 7v6H2z' fill='#aeb8c7'/>" + line('M13 29l11 9.500L13 48M32 49h16', '#5fe39a', 6.500))

# ------------------------------------------------------------ code and data

I['web'] = screen('#f07a35', put('globe', 32, 38.500, 30, '#fff', '#ee7431'))
SMALL['web'] = svg("<rect x='2' y='6' width='60' height='52' rx='7' fill='url(#a)'/><path d='M2 13a7 7 0 0 1 7-7h46a7 7 0 0 1 7 7v4H2z' fill='#f4e3d8'/>" + put('globe', 32, 37.500, 34, '#fff', '#e8692a'), grad('a', '#ff9f5f', '#e0601f'))
I['shader'] = svg("<circle cx='32' cy='32' r='27' fill='url(#a)'/><circle cx='32' cy='32' r='27' fill='url(#g)'/><ellipse cx='22' cy='18' rx='8' ry='5' fill='#fff' opacity='.7' transform='rotate(-35 22 18)'/>", "<linearGradient id='a' x1='0' y1='0' x2='1' y2='1'><stop offset='0' stop-color='#ffb052'/><stop offset='.5' stop-color='#ec4f93'/><stop offset='1' stop-color='#5a3fd0'/></linearGradient><radialGradient id='g' cx='.35' cy='.3' r='.8'><stop offset='.5' stop-color='#000' stop-opacity='0'/><stop offset='1' stop-color='#000' stop-opacity='.35'/></radialGradient>")
for k, m, c in (('sql', 'database', '#efb23a'), ('json', 'braces', '#f2b53a'), ('xml', 'angles', '#f08a4a'), ('yaml', 'sliders', '#9aa7ba'), ('projectfile', 'diagram', '#a07af0')):
    I[k], SMALL[k] = pictured(m, c)
I['patch'] = paper("<rect x='16' y='22' width='32' height='9' rx='2' fill='#c9efd6'/><rect x='16' y='41' width='32' height='9' rx='2' fill='#fbd3d0'/>" + line('M21 26.500h5M23.500 24v5M30 26.500h13', '#23985a', 2.400) + line('M21 45.500h5M30 45.500h9', '#d8453f', 2.400) + line('M18 14h14M18 36h24'))
for k, (letters, c, _) in languages(HERE + '/../languages.txt').items():
    I[k], SMALL[k] = code(letters, c)
for k, (letters, c, _) in languages(HERE + '/../tools.txt', 'tool-').items():
    # the light card, with a cog: a tool's settings
    light = lambda inner, w: svg(f"<rect x='6' y='6' width='52' height='52' rx='7' fill='url(#k)' stroke='{EDGE}' stroke-width='1.200'/><path d='M6 13a7 7 0 0 1 7-7h{w - 7}v52h-{w - 7}a7 7 0 0 1-7-7z' fill='{darker(c, .08)}'/>" + inner, grad('k', '#ffffff', '#dde3ec'))
    I[k] = light(word(letters, 36.7, 34, 35, 30, darker(c, .42)) + cog(46.500, 47, 9.500, '#67768c', '#eef1f5', 8), 9)
    SMALL[k] = light(word(letters, 38, 43.5, 38, 42, darker(c, .45)), 13)

# ------------------------------------------------------------ settings, keys, safety

I['settings'] = svg(cog(32, 32, 28, 'url(#a)', '#eef1f5', 9, .3), span('a', '#b3bdcb', '#5f6d82', 4, 60))
I['registry'] = svg("<path d='M20 24l14-7 14 7-14 7z' fill='#8fe0d2'/><path d='M20 24l14 7v15l-14-7z' fill='#33b19d'/><path d='M48 24l-14 7v15l14-7z' fill='#1c8272'/><g transform='translate(-14 14)'><path d='M20 24l14-7 14 7-14 7z' fill='#a9cdfc'/><path d='M20 24l14 7v15l-14-7z' fill='#4a8ef0'/><path d='M48 24l-14 7v15l14-7z' fill='#2560c0'/></g><g transform='translate(9 -14) rotate(12 34 28)'><path d='M20 24l14-7 14 7-14 7z' fill='#ffd9a8'/><path d='M20 24l14 7v15l-14-7z' fill='#f2a03d'/><path d='M48 24l-14 7v15l14-7z' fill='#c87316'/></g>")
I['lock'] = svg("<path d='M18 30V20a14 14 0 0 1 28 0v10' fill='none' stroke='url(#s)' stroke-width='7'/><rect x='9' y='27' width='46' height='33' rx='6' fill='url(#a)'/><circle cx='32' cy='41' r='5' fill='#5a3d05'/><path d='M29.800 42h4.400l1.300 10h-7z' fill='#5a3d05'/>", span('s', '#c9d1dc', '#8792a3', 6, 30) + grad('a', '#ffd45e', '#dd9a1c'))
I['key'] = solid('key', '#dfa02a', 60, '#fff6df')
I['passwords'] = svg("<rect x='5' y='5' width='54' height='50' rx='7' fill='url(#a)'/><rect x='11' y='11' width='42' height='38' rx='4' fill='#fff' opacity='.14'/><circle cx='32' cy='30' r='13' fill='#e6ebf2'/><circle cx='32' cy='30' r='9' fill='#59657a'/>" + line('M32 23.500v13M25.500 30h13', '#e6ebf2', 3) + "<rect x='11' y='55' width='9' height='5' rx='1.500' fill='#454e60'/><rect x='44' y='55' width='9' height='5' rx='1.500' fill='#454e60'/><rect x='54' y='21' width='5' height='18' rx='2' fill='#ffd45e'/>", grad('a', '#8b97aa', '#525d70'))
I['certificate'] = svg(f"<rect x='4' y='8' width='56' height='40' rx='4' fill='url(#w)' stroke='{EDGE}' stroke-width='1.200'/><rect x='8.500' y='12.500' width='47' height='31' rx='1.500' fill='none' stroke='#e5c77c' stroke-width='1.800'/>" + line('M20 20h24', '#8f9bad', 3.400) + line('M16 28h18M16 35h12') + "<path d='M39 42l-4 18 9-5 9 5-4-18z' fill='#c22f2f'/><circle cx='44' cy='38' r='10' fill='url(#a)'/><circle cx='44' cy='38' r='5' fill='#fff3cf'/>", grad('w', *WHITE) + grad('a', '#ffd45e', '#dd9a1c'))
I['encrypted'] = solid('shield', '#2f8f7f')
I['checksum'], SMALL['checksum'] = pictured('hash', '#7fc7a0', 30)

# ------------------------------------------------------------ fonts, 3D, building, maps

I['font'] = svg("<path d='M10 40h44v14a5 5 0 0 1-5 5H15a5 5 0 0 1-5-5z' fill='url(#s)'/><path d='M10 49h44' stroke='#3c4350' stroke-width='3'/><rect x='10' y='4' width='44' height='41' rx='5' fill='url(#a)'/><rect x='10.700' y='4.700' width='42.600' height='39.600' rx='4.400' fill='none' stroke='#fff' stroke-opacity='.6' stroke-width='1.400'/>" + text('Aa', 32, 25, 34, 24, '#2c3340'), grad('a', '#dfe4ec', '#aab4c3') + grad('s', '#7f8a9b', '#555e6e'))
CUBE = lambda a, b, c: f"<path d='M32 4l25 13.500L32 31 7 17.500z' fill='{a}'/><path d='M7 17.500L32 31v29L7 46.500z' fill='{b}'/><path d='M57 17.500L32 31v29l25-13.500z' fill='{c}'/>"
I['model'] = svg(CUBE('#cdb4ff', '#8d5df0', '#6236bd'))
I['scene'] = svg(CUBE('#ffd9a8', '#f2963d', '#c96a16') + "<circle cx='32' cy='31' r='5' fill='#fff'/><circle cx='32' cy='4' r='3.500' fill='#3a4152'/><circle cx='7' cy='17.500' r='3.500' fill='#3a4152'/><circle cx='57' cy='17.500' r='3.500' fill='#3a4152'/><circle cx='7' cy='46.500' r='3.500' fill='#3a4152'/><circle cx='57' cy='46.500' r='3.500' fill='#3a4152'/><circle cx='32' cy='60' r='3.500' fill='#3a4152'/>")
I['cad'] = svg("<path d='M9 7.500v45A4.500 4.500 0 0 0 13.500 57h45a2 2 0 0 0 1.400-3.400L12.400 6.100A2 2 0 0 0 9 7.500zM20 31l15.500 15.500H20z' fill='url(#a)' fill-rule='evenodd'/>" + line('M9 17h5M9 25h5M9 41h5M9 49h5', '#0f5f54', 2.400) + "<g transform='rotate(45 44 20)'><rect x='27' y='15.500' width='34' height='9' rx='2' fill='#ffc84a'/><path d='M33 15.500v4M39 15.500v4M45 15.500v4M51 15.500v4' stroke='#8a5a08' stroke-width='1.800'/></g>", grad('a', '#6fdccb', '#1f9382'))
I['print3d'] = svg("<path d='M6 6h52v6H6z' fill='#59657a'/><path d='M8 12h5v46H8zM51 12h5v46h-5z' fill='#8b97aa'/><path d='M23 12h18v11l-6 8h-6l-6-8z' fill='#e8792f'/><path d='M4 55h56v5H4z' fill='#454e60'/>" + "<path d='M32 34l12 5.500-12 5.500-12-5.500z' fill='#cdb4ff'/><path d='M20 39.500L32 45v10H20z' fill='#8d5df0'/><path d='M44 39.500L32 45v10h12z' fill='#6236bd'/>")
I['circuit'] = svg("<rect x='5' y='5' width='54' height='54' rx='6' fill='url(#a)'/>" + line('M5 20h12l6 6M5 44h10l8-8M59 18H46l-6 6M59 46H48l-8-8M32 5v14M32 45v14', '#a9efc4', 2.600) + "<rect x='22' y='22' width='20' height='20' rx='2.500' fill='#262b36'/><circle cx='27' cy='27' r='1.700' fill='#fff' opacity='.7'/><g fill='#ffd45e'><circle cx='13' cy='13' r='3'/><circle cx='51' cy='13' r='3'/><circle cx='13' cy='51' r='3'/><circle cx='51' cy='51' r='3'/></g>", grad('a', '#37a866', '#1c6d40'))
I['map'] = svg("<path d='M4 15l18-7 20 7 18-7v42l-18 7-20-7-18 7z' fill='#dff0d8'/><path d='M22 8l20 7v42l-20-7z' fill='#c3e2b9'/><path d='M4 38c10-6 12 4 20-2s8-14 18-12 10 4 18-2v9c-8 6-12 3-18 2s-10 8-18 13S12 42 4 48z' fill='#8cc8f2'/><path d='M22 8v42M42 15v42' stroke='#7fae74' stroke-width='1.600'/><path d='M43 41C36 33 32.500 28.500 32.500 22.500a10.500 10.500 0 0 1 21 0C53.500 28.500 50 33 43 41z' fill='url(#a)'/><circle cx='43' cy='22.500' r='4.200' fill='#fff'/>", grad('a', '#ff7a6e', '#cf2e25'))

# ------------------------------------------------------------ games, AI, the rest

I['cartridge'] = svg("<path d='M11 4h42a5 5 0 0 1 5 5v46a5 5 0 0 1-5 5h-7v-6H18v6h-7a5 5 0 0 1-5-5V9a5 5 0 0 1 5-5z' fill='url(#a)'/><rect x='14' y='13' width='36' height='27' rx='3' fill='#fff'/><path d='M14 34l11-10 8 7 6-5 11 9v2a3 3 0 0 1-3 3H17a3 3 0 0 1-3-3z' fill='#7c51d8'/><circle cx='41' cy='20' r='3.500' fill='#ffb52e'/>" + line('M18 8.500h28', '#fff', 2).replace("fill='none'", "fill='none' opacity='.4'"), grad('a', '#a4afc0', '#66738a'))
I['gamedata'] = svg("<path d='M19 15h26c10 0 16 11 16 24 0 8-3 13-8.500 13-5 0-7.500-4-10.500-9H22c-3 5-5.500 9-10.500 9C6 52 3 47 3 39c0-13 6-24 16-24z' fill='url(#a)'/>" + line('M20 23v12M14 29h12', '#fff', 4.600) + "<circle cx='41' cy='33' r='3.500' fill='#ffd45e'/><circle cx='49' cy='25.500' r='3.500' fill='#ff7f8c'/><circle cx='41' cy='21' r='2.600' fill='#8ce0c0'/>", grad('a', '#8f7af0', '#5b3fc0'))
I['savegame'] = svg("<path d='M10 5h36l13 13v36a5 5 0 0 1-5 5H10a5 5 0 0 1-5-5V10a5 5 0 0 1 5-5z' fill='url(#a)'/><path d='M17 5h25v16a2 2 0 0 1-2 2H19a2 2 0 0 1-2-2z' fill='#dfe4ec'/><rect x='32' y='8' width='6' height='11' rx='1.500' fill='#59657a'/><rect x='13' y='32' width='38' height='27' rx='2.500' fill='#fff'/>" + line('M20 41h24M20 50h16'), grad('a', '#a98bf5', '#6a43cc'))
I['aimodel'] = svg("<path d='M32 5v10' stroke='#59657a' stroke-width='3.600'/><circle cx='32' cy='6.500' r='4.500' fill='#ffd45e'/><rect x='3' y='28' width='8' height='16' rx='3.500' fill='#59657a'/><rect x='53' y='28' width='8' height='16' rx='3.500' fill='#59657a'/><rect x='8' y='14' width='48' height='44' rx='11' fill='url(#a)'/><rect x='15' y='23' width='34' height='26' rx='8' fill='#1f2a36'/><circle cx='24.500' cy='33' r='4' fill='#7ff0d8'/><circle cx='39.500' cy='33' r='4' fill='#7ff0d8'/>" + line('M26 42.500h12', '#7ff0d8', 2.800), grad('a', '#5fd3c2', '#1f8f80'))
I['link'] = solid('link', '#2f8fe0', 58)
I['remote'] = monitor('#2f73da', line('M20 20l7 7.500-7 7.500M44 20l-7 7.500 7 7.500', '#fff', 4.600))
I['download'] = svg("<path d='M4 36h14l4 8h20l4-8h14v17a6 6 0 0 1-6 6H10a6 6 0 0 1-6-6z' fill='url(#t)'/><path d='M26 5h12v18h10L32 40 16 23h10z' fill='url(#a)' stroke='#1c7a4a' stroke-width='1' stroke-linejoin='round'/>", grad('t', '#a4afc0', '#66738a') + grad('a', '#6fdc9a', '#2a9d5c'))
I['torrent'] = svg("<path d='M6 5h16v27a10 10 0 0 0 20 0V5h16v27a26 26 0 0 1-52 0z' fill='url(#a)'/><path d='M6 5h16v11H6zM42 5h16v11H42z' fill='#e6ebf2' stroke='#a9b3c1'/>", grad('a', '#fb7068', '#c42f29'))
I['backup'] = svg("<rect x='3' y='6' width='58' height='15' rx='4' fill='url(#b)'/><path d='M7 21h50v32a5 5 0 0 1-5 5H12a5 5 0 0 1-5-5z' fill='url(#a)'/><rect x='23' y='28' width='18' height='6' rx='3' fill='#6b4322'/><path d='M7 21h50v3H7z' fill='#000' opacity='.14'/>" + "<circle cx='47' cy='46' r='14' fill='#fff'/><circle cx='47' cy='46' r='11.500' fill='#2f73da'/>" + line('M47 39.500V46.500l4.500 3', '#fff', 3), grad('a', '#d8a470', '#a5703f') + grad('b', '#e8bd90', '#c08a55'))
I['temporary'] = svg("<path d='M14 6h36M14 58h36' stroke='#59657a' stroke-width='6' stroke-linecap='round'/><path d='M18 9h28c0 11-3 17-11 23 8 6 11 12 11 23H18c0-11 3-17 11-23C21 26 18 20 18 9z' fill='#dcebf7' stroke='#8ea3b8' stroke-width='2'/><path d='M22.500 19h19c-1.500 4-4.500 7.500-9.500 11-5-3.500-8-7-9.500-11zM32 36c6 4 9.500 9 10.500 17h-21c1-8 4.500-13 10.500-17z' fill='#f0b03c'/>")
I['crash'] = solid('bug', '#d8453f', 58)
I['help'] = svg("<circle cx='32' cy='32' r='28' fill='url(#a)'/>" + text('?', 32, 32, 22, 34, '#fff'), grad('a', '#7fb6fb', '#2f73da'))
I['theme'] = svg(put('brush', 32, 32, 58, 'url(#a)', '#fff'), "<linearGradient id='a' gradientUnits='userSpaceOnUse' x1='28' y1='2' x2='2' y2='30'><stop offset='0' stop-color='#8b97aa'/><stop offset='.5' stop-color='#59657a'/><stop offset='.55' stop-color='#ff7fae'/><stop offset='1' stop-color='#8a4fe0'/></linearGradient>")
I['docker'] = svg(put('containers', 32, 31, 60, 'url(#a)', '#fff'), span('a', '#5cc0f5', '#1f7fc4', 4, 30))
I['git'] = svg("<rect x='12' y='12' width='40' height='40' rx='6' fill='url(#a)' transform='rotate(45 32 32)'/>" + put('branch', 32.500, 32, 30, '#fff', '#fff'), grad('a', '#ff8a5c', '#d8482a', 1, 1))
I['build'] = svg(put('hammer', 32, 32, 60, 'url(#a)', '#fff').replace("<rect x='14' y='11' width='5.5' height='19' rx='2.2' fill='url(#a)'/>", "<rect x='14' y='11' width='5.500' height='19' rx='2.200' fill='#c08a52'/>"), span('a', '#a4afc0', '#59657a', 2, 14))
I['readme'] = svg("<path d='M32 13C25 8 16 6 4 6v45c12 0 21 1.500 28 7 7-5.500 16-7 28-7V6C48 6 39 8 32 13z' fill='#2a67c6'/><path d='M32 14.500C26 10 18 8.500 8 8.500v38c10 0 18 1.500 24 6z' fill='#fff'/><path d='M32 14.500C38 10 46 8.500 56 8.500v38c-10 0-18 1.500-24 6z' fill='#e7ebf1'/>" + line('M13.500 18c5 .3 9 1.200 13 3M13.500 26c5 .3 9 1.200 13 3M13.500 34c5 .3 9 1.200 13 3M50.500 18c-5 .3-9 1.200-13 3M50.500 26c-5 .3-9 1.200-13 3', '#a9b3c1', 2.600))
I['changelog'] = paper(put('history', 33, 38, 30, '#2f73da', '#fff') + line('M18 13h14'))
I['unknown'] = paper('')
I['blank'] = paper(line('M18 24h27M18 32h27M18 40h27M18 48h14'))

# ------------------------------------------------------------ files known by name

for k, c in (('agent', '#1f9c8a'), ('agent-claude', '#d97046'), ('agent-gemini', '#4a7ff0'), ('agent-openai', '#4a5568'), ('agent-cursor', '#59657a'), ('agent-copilot', '#8a55e6')):
    # instructions with the one they're for
    I[k] = paper(line('M18 13h14M18 20h10') + f"<path d='M32 25v5' stroke='{darker(c, .2)}' stroke-width='2.600'/><circle cx='32' cy='24.500' r='2.800' fill='{c}'/><rect x='14.500' y='37' width='4' height='9' rx='2' fill='{darker(c, .2)}'/><rect x='45.500' y='37' width='4' height='9' rx='2' fill='{darker(c, .2)}'/><rect x='17' y='29.500' width='30' height='24' rx='6.500' fill='url(#a)'/><rect x='21' y='34.500' width='22' height='13.500' rx='5' fill='#1f2633'/><circle cx='27.500' cy='41' r='2.500' fill='#fff'/><circle cx='36.500' cy='41' r='2.500' fill='#fff'/>", grad('a', lighter(c, .25), darker(c, .08)))
    SMALL[k] = svg(f"<path d='M12 2h27l15 15v40a5 5 0 0 1-5 5H12a5 5 0 0 1-5-5V7a5 5 0 0 1 5-5z' fill='#f5f7fa' stroke='#8d99aa' stroke-width='2.400'/><path d='M39 2l15 15H42a3 3 0 0 1-3-3z' fill='#b9c3d0'/><rect x='4' y='22' width='54' height='34' rx='9' fill='{c}'/><rect x='11' y='29' width='40' height='20' rx='7' fill='#1f2633'/><circle cx='22.500' cy='39' r='5' fill='#fff'/><circle cx='39.500' cy='39' r='5' fill='#fff'/>")
I['modelfile'], SMALL['modelfile'] = pictured('robot', '#5fd3c2', 34)
for k, m, c in (('story', 'components', '#ff6a9a'), ('typedef', 'code', '#4a8fe0'), ('kubernetes', 'wheel', '#5a8ae8'), ('webserver', 'server', '#7cc27a'), ('unit', 'power', '#9aa7ba')):
    I[k], SMALL[k] = pictured(m, c, 33)
I['test'] = svg("<path d='M22 4h20v5h-3v15l16 27a6 6 0 0 1-5.200 9H14.200A6 6 0 0 1 9 51l16-27V9h-3z' fill='#e4f1f6' stroke='#8ea3b8' stroke-width='1.600'/><path d='M20 36h24l10 16.500a4.500 4.500 0 0 1-3.900 6H13.900a4.500 4.500 0 0 1-3.900-6z' fill='url(#a)'/><rect x='20' y='3' width='24' height='6.500' rx='3' fill='#8b97aa'/><circle cx='27' cy='46' r='3.200' fill='#fff' opacity='.8'/><circle cx='37' cy='51' r='2.400' fill='#fff' opacity='.8'/><circle cx='35' cy='42' r='1.800' fill='#fff' opacity='.8'/>", grad('a', '#74dc95', '#2a9d58'))
for k, m, c in (('people', 'people', '#2f73da'), ('funding', 'heart', '#e0508a'), ('security', 'shield', '#d9433d'), ('howto', 'wrench', '#59657a'), ('design', 'diagram', '#5560d8'), ('issue', 'bug', '#d9433d'), ('quality', 'gauge', '#319a55'), ('update', 'history', '#1f9c8a'), ('docsite', 'book', '#2f73da'), ('hosts', 'globe', '#1f9c8a'), ('startfile', 'power', '#59657a'), ('workspace', 'sliders', '#2f73da')):
    I[k] = paper(line('M18 13h14') + put(m, 32, 38.500, 31, 'url(#a)', '#f6f8fb', lighter(c, .5)), span('a', lighter(c, .15), darker(c, .1)))
    SMALL[k] = svg(f"<path d='M12 2h27l15 15v40a5 5 0 0 1-5 5H12a5 5 0 0 1-5-5V7a5 5 0 0 1 5-5z' fill='#fbfcfe' stroke='#8d99aa' stroke-width='2.400'/><path d='M39 2l15 15H42a3 3 0 0 1-3-3z' fill='#b9c3d0'/>" + put(m, 30.500, 38.500, 38, darker(c, .05), '#fbfcfe', lighter(c, .45)))
I['todo'] = svg(f"<rect x='9' y='8' width='46' height='53' rx='5' fill='url(#b)'/><rect x='14' y='14' width='36' height='42' rx='2' fill='url(#w)'/><rect x='21' y='3' width='22' height='11' rx='3.500' fill='#8b97aa'/><circle cx='32' cy='7' r='2' fill='#3a4152'/>" + ''.join(f"<rect x='18.500' y='{y}' width='8' height='8' rx='2' fill='{'#35b06b' if y < 40 else '#fff'}' stroke='{'#35b06b' if y < 40 else '#a9b3c1'}' stroke-width='1.600'/>" for y in (20, 31.5, 43)) + line('M20.500 24l1.700 1.700 2.800-3.400M20.500 35.500l1.700 1.700 2.800-3.400', '#fff', 1.900) + line('M31 24h14M31 35.500h14M31 47h9'), grad('b', '#d3a272', '#a5703f') + grad('w', *WHITE))
I['version'] = svg("<path d='M30 5h22a6 6 0 0 1 6 6v22a6 6 0 0 1-1.800 4.300L36 57.500a6 6 0 0 1-8.500 0L6.500 36.500a6 6 0 0 1 0-8.500L25.700 6.800A6 6 0 0 1 30 5z' fill='url(#a)'/><circle cx='46.500' cy='16.500' r='4.500' fill='#fff'/>" + "<g transform='rotate(-45 28 35)'>" + text('v1', 28, 35, 18, 13, '#fff') + '</g>', grad('a', '#ffb06a', '#e06a24'))
I['ci'] = svg(line('M14 32h36', '#8b97aa', 5) + "<circle cx='12' cy='32' r='9.500' fill='#35b06b'/><circle cx='32' cy='32' r='9.500' fill='#35b06b'/><circle cx='52' cy='32' r='9.500' fill='#f0a52c'/>" + line('M8 32.200l3 3 5-6M28 32.200l3 3 5-6', '#fff', 3) + line('M52 26.500V32l3.500 2.200', '#fff', 2.800) + line('M12 14v5M12 14h20M52 50v-5M52 50H32', '#8b97aa', 3.600) + "<circle cx='32' cy='14' r='4' fill='#59657a'/><circle cx='32' cy='50' r='4' fill='#59657a'/>")
SMALL['ci'] = svg(line('M16 32h34', '#8b97aa', 6) + "<circle cx='16' cy='32' r='14' fill='#35b06b'/><circle cx='48' cy='32' r='14' fill='#f0a52c'/>" + line('M9.500 32.500l5 5 8-10', '#fff', 5) + line('M48 24v8.500l5 3', '#fff', 5))
I['hosting'] = svg(CLOUD_AT + "<path d='M32 29l9 10h-5.500v9h-7v-9H23z' fill='#fff'/>", grad('a', '#8d97f7', '#5560d8'))
I['website'] = screen('#e8eef7', put('search', 32, 38.500, 28, '#2f73da', '#f4f7fb'), '#67768c')
I['systemfile'] = svg(f"<rect x='7' y='5' width='50' height='54' rx='6' fill='url(#a)'/><rect x='13' y='11' width='38' height='42' rx='3' fill='#fff' opacity='.16'/>" + cog(32, 32, 15, '#f3f5f8', '#67768c'), grad('a', '#9aa7ba', '#5f6d82'))
I['translation'] = svg("<path d='M9 5h32a6 6 0 0 1 6 6v18a6 6 0 0 1-6 6H22L11 44v-9H9a6 6 0 0 1-6-6V11a6 6 0 0 1 6-6z' fill='url(#a)'/>" + text('A', 25, 20, 17, 17, '#fff') + "<path d='M27 24h28a6 6 0 0 1 6 6v17a6 6 0 0 1-6 6h-2v8l-11-8H27a6 6 0 0 1-6-6V30a6 6 0 0 1 6-6z' fill='#f7f9fc' stroke='#8d99aa' stroke-width='1.600'/>" + line('M41 28v3.500M32 32.500h18M46 33c-1.500 6.500-6 11-12.500 13.500M36 33c1.500 6 6 10.500 12.500 13.500', '#2a67c6', 3), grad('a', '#6fadfa', '#2f73da'))
I['template'] = svg(f"<rect x='7' y='5' width='50' height='54' rx='6' fill='url(#w)' stroke='#1f9c8a' stroke-width='2.600' stroke-dasharray='5.500 4' stroke-linecap='round'/><rect x='14' y='12' width='36' height='10' rx='2.500' fill='#1f9c8a'/><rect x='14' y='27' width='15' height='25' rx='2.500' fill='#8fd9cd'/><rect x='34' y='27' width='16' height='11' rx='2.500' fill='#8fd9cd'/><rect x='34' y='42' width='16' height='10' rx='2.500' fill='#cfeee9'/>", grad('w', *WHITE))
I['feed'] = svg("<rect x='5' y='5' width='54' height='54' rx='12' fill='url(#a)'/><circle cx='18.500' cy='45.500' r='5' fill='#fff'/>" + line('M14 30a20 20 0 0 1 20 20M14 16.500a33.500 33.500 0 0 1 33.500 33.500', '#fff', 6), grad('a', '#ffab5e', '#e8692a'))
I['request'] = screen('#7c51d8', line('M14 34h27l-7-6.500M50 45H23l7 6.500', '#fff', 4.200))
I.update(badges())
