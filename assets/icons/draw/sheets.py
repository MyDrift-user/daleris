"""Sheets: every file is the same sheet of paper. The folded corner has the colour, the sheet shows what's in it."""
from parts import *
from folders import COLOURS, HERE, PLACES, table

EDGE = '#a3aebd'
I, SMALL = {}, {}
WHITE = ('#ffffff', '#eceff5')
DARK = ('#566077', '#2f3546')


def page(c, inner, face=WHITE, defs='', edge=EDGE):
    return svg(f"<path d='M13 2.600h23.500L55.400 21.500V56a5.400 5.400 0 0 1-5.400 5.400H13A5.400 5.400 0 0 1 7.600 56V8A5.400 5.400 0 0 1 13 2.600z' fill='url(#w)' stroke='{edge}' stroke-width='1.200'/>{inner}<path d='M36.500 2.600L55.400 21.500H41.500a5 5 0 0 1-5-5z' fill='url(#c)'/>", grad('w', *face) + grad('c', lighter(c, .3), darker(c, .06), 1, 1) + defs)


def little(c, inner, face='#fbfcfe', defs='', edge='#8794a6'):
    """For the list: a wider sheet, a bigger corner and less on it."""
    return svg(f"<path d='M11 2h26l21 21v33a6 6 0 0 1-6 6H11a6 6 0 0 1-6-6V8a6 6 0 0 1 6-6z' fill='{face}' stroke='{edge}' stroke-width='2.400'/>{inner}<path d='M37 1.500L58.500 23H42a5 5 0 0 1-5-5z' fill='{c}'/>", defs)


def leaf(k, name, c, soft=None, size=30, cy=40.5):
    I[k] = page(c, put(name, 31.500, cy, size, 'url(#m)', '#f6f8fb', soft or lighter(c, .5)), defs=span('m', lighter(c, .1), darker(c, .1)))
    SMALL[k] = little(c, put(name, 31.500, 41, 37, darker(c, .06), '#fbfcfe', soft or lighter(c, .45)))


def dark(k, c, inner, small):
    I[k], SMALL[k] = page(c, inner, DARK, edge='#2a303e'), little(c, small, '#3c4456', edge='#2a303e')


# ------------------------------------------------------------ folders and drives

def folder(colour=None, name=None):
    a, b = '#f9d27a', '#e9b148'
    back = "<path d='M4 15a4.500 4.500 0 0 1 4.500-4.500H24l6.500 6.500h25A4.500 4.500 0 0 1 60 21.500V32H4z' fill='#dba23a'/>"
    big, small = '', ''
    if name:
        c = COLOURS[colour][1]
        # a label stuck on the front, as on a real one
        big = f"<rect x='17' y='30.500' width='30' height='21.500' rx='2.500' fill='#fff'/><path d='M17 33a2.500 2.500 0 0 1 2.500-2.500h25a2.500 2.500 0 0 1 2.500 2.500v.8H17z' fill='{c}'/>" + put(name, 32, 42.700, 15.500, c, '#fff', lighter(c, .5))
        small = f"<rect x='12' y='21' width='40' height='33' rx='4' fill='#fff'/>" + put(name, 32, 37.500, 28, darker(c, .1), '#fff', lighter(c, .4))
    return svg(back + "<path d='M10 28V16.500h31l9 9V30H10z' fill='#fff'/><path d='M41 16.500l9 9h-9z' fill='#c9d2de'/><path d='M4 27h56v23.500a4.500 4.500 0 0 1-4.500 4.500h-47A4.500 4.500 0 0 1 4 50.500z' fill='url(#f)'/><path d='M4.500 27.700h55' stroke='#fff' stroke-opacity='.5' stroke-width='1.400'/>" + big, grad('f', a, b)), \
        svg("<path d='M2 12a5 5 0 0 1 5-5h17l7.500 7H57a5 5 0 0 1 5 5v11H2z' fill='#d3962c'/><path d='M2 " + ("18" if name else "22") + "h60v31a5 5 0 0 1-5 5H7a5 5 0 0 1-5-5z' fill='url(#f)'/>" + small, grad('f', '#f9d27a', '#ecb54c'))


I['folder'], SMALL['folder'] = folder()
# the PC itself, not a folder
I['place-pc'] = svg(f"<path d='M21 46h10v7H21z' fill='#c9d2de'/><path d='M13.500 55h25' stroke='{EDGE}' stroke-width='4' stroke-linecap='round'/><rect x='2.600' y='9.600' width='47' height='36.500' rx='4.500' fill='url(#w)' stroke='{EDGE}' stroke-width='1.200'/><rect x='7' y='14' width='38' height='27.500' rx='2' fill='url(#c)'/><rect x='41' y='18.600' width='20.400' height='39' rx='4' fill='url(#w)' stroke='{EDGE}' stroke-width='1.200'/>" + line('M46.500 26h9.500M46.500 32h9.500', '#2f73da', 2.800) + "<circle cx='51.200' cy='49' r='3' fill='#35b06b'/>", grad('w', *WHITE) + grad('c', lighter('#2f73da', .3), darker('#2f73da', .06)))
SMALL['place-pc'] = svg("<path d='M20 47h12v8H20z' fill='#8794a6'/><path d='M13 57h26' stroke='#8794a6' stroke-width='5' stroke-linecap='round'/><rect x='2' y='8' width='50' height='39' rx='5' fill='#fbfcfe' stroke='#8794a6' stroke-width='2.400'/><rect x='8' y='14' width='38' height='27' rx='2' fill='#3f82e0'/><rect x='41' y='18' width='21' height='42' rx='4.500' fill='#fbfcfe' stroke='#8794a6' stroke-width='2.400'/><path d='M47 28h9' stroke='#2f73da' stroke-width='4.500' stroke-linecap='round'/><circle cx='51.500' cy='49' r='4' fill='#35b06b'/>")
for k, (c, m) in PLACES.items():
    I['place-' + k], SMALL['place-' + k] = folder(c, m)
for k, (c, m, _) in table().items():
    I['folder-' + k], SMALL['folder-' + k] = folder(c, m)


def drive(c, name=None, light='#56e39f'):
    return svg(f"<rect x='3.600' y='15.600' width='56.800' height='32.800' rx='5.500' fill='url(#w)' stroke='{EDGE}' stroke-width='1.200'/><path d='M44 15.600h10.900a5.500 5.500 0 0 1 5.500 5.500v21.800a5.500 5.500 0 0 1-5.500 5.500H44z' fill='url(#c)'/><circle cx='52.200' cy='40' r='2.900' fill='{light}'/>" + (put(name, 23.800, 32, 22, c, '#fff', lighter(c, .5)) if name else line('M12 26.500h23M12 36.500h14', '#aab4c2', 3.400)), grad('w', *WHITE) + grad('c', lighter(c, .16), darker(c, .14)))


I['drive'] = drive('#67768c')
I['drive-system'] = drive('#2f73da', 'panes')
I['drive-network'] = drive('#1f9c8a', 'globe')
I['drive-ram'] = drive('#319a55', 'chip')
I['drive-usb'] = svg(f"<rect x='3' y='23' width='17' height='18' rx='2' fill='#c9d2de' stroke='{EDGE}'/><rect x='7' y='27' width='5' height='3.500' fill='#59657a'/><rect x='7' y='33.500' width='5' height='3.500' fill='#59657a'/><rect x='18' y='16' width='43' height='32' rx='6' fill='url(#w)' stroke='{EDGE}' stroke-width='1.200'/><path d='M46 16h9a6 6 0 0 1 6 6v20a6 6 0 0 1-6 6h-9z' fill='url(#c)'/>" + line('M26 27h13M26 36h9', '#aab4c2', 3.400), grad('w', *WHITE) + grad('c', '#ff9f5f', '#dc5f22'))
RING = f"<circle cx='32' cy='32' r='28' fill='url(#w)' stroke='{EDGE}' stroke-width='1.200'/><path d='M32 4a28 28 0 0 1 28 28H43a11 11 0 0 0-11-11z' fill='url(#c)'/><path d='M4 32a28 28 0 0 0 28 28V43a11 11 0 0 1-11-11z' fill='url(#c)' opacity='.35'/><circle cx='32' cy='32' r='10.500' fill='#fff' stroke='{EDGE}'/><circle cx='32' cy='32' r='4' fill='#59657a'/>"
I['drive-optical'] = svg(RING, grad('w', *WHITE) + grad('c', '#8d97f7', '#5560d8'))
AT = 'M50 50H17a14 14 0 0 1-2.800-27.700A18 18 0 0 1 48.700 23.300 13.500 13.500 0 0 1 50 50z'
for k, c in (('other', '#2f7fd6'), ('google', '#2f9e4d'), ('dropbox', '#0b5ee8'), ('icloud', '#8b97aa')):
    I['cloud-' + k] = svg(f"<path d='{AT}' fill='url(#w)' stroke='{c}' stroke-width='3.600'/><path d='M50 50H17a14 14 0 0 1-13.600-10.500h59A13.500 13.500 0 0 1 50 50z' fill='{c}'/>", grad('w', *WHITE))

# ------------------------------------------------------------ documents

def written(c):
    return page(c, line('M15 16h12', c, 5) + line('M14.500 27h34M14.500 35h34', '#aab4c2', 3.200) + f"<rect x='13' y='41.500' width='14' height='12' rx='1.500' fill='{lighter(c, .4)}'/>" + line('M33.500 43.500h15M33.500 51.500h10', '#aab4c2', 3.200)), \
        little(c, line('M16 17h10', c, 7) + line('M16 32h31M16 42h31M16 52h18', c, 5.500))


I['word'], SMALL['word'] = written('#2f6fe0')
I['pages'], SMALL['pages'] = written('#f08a2c')
I['richtext'], SMALL['richtext'] = written('#2aa08f')
I['pdf'] = page('#dc3a30', text('PDF', 31.500, 36.500, 35, 14, '#d5352b') + line('M14.500 51.500h34', '#aab4c2', 3.200))
SMALL['pdf'] = little('#dc3a30', text('PDF', 31.500, 42, 44, 19, '#d5352b'))
leaf('print', 'printer', '#67768c')
I['text'] = page('#94a1b4', line('M14.500 16h12M14.500 25.500h20M14.500 35h34M14.500 43.500h34M14.500 52h18', '#8794a6', 3.400))
SMALL['text'] = little('#94a1b4', line('M16 17h10M16 32h31M16 42h31M16 52h18', '#7c899b', 5.500))
I['log'] = page('#67768c', line('M22.500 16h6M22.500 27h26M22.500 35.500h26M22.500 44h26M22.500 52.500h15', '#8794a6', 3.200) + ''.join(f"<circle cx='14.500' cy='{y}' r='2.600' fill='{c}'/>" for y, c in ((16, '#35b06b'), (27, '#35b06b'), (35.5, '#35b06b'), (44, '#f0a52c'), (52.5, '#e0483f'))))
SMALL['log'] = little('#67768c', line('M27 32h20M27 42h20M27 52h12', '#7c899b', 5.500) + ''.join(f"<circle cx='16' cy='{y}' r='4' fill='{c}'/>" for y, c in ((32, '#35b06b'), (42, '#f0a52c'), (52, '#e0483f'))))
for k, m, c in (('markdown', 'markdown', '#2f73da'), ('latex', 'formula', '#1f9c8a'), ('ebook', 'book', '#1f9c8a'), ('comic', 'speech', '#e8503f'), ('notebook', 'notebook', '#ec6f2a'), ('diagram', 'diagram', '#5560d8'), ('project', 'gantt', '#319a55'),
                ('database', 'database', '#d6962a'), ('columns', 'columns', '#1f9c8a'), ('mail', 'mail', '#2f73da'), ('mailbox', 'inbox', '#2f73da'), ('calendar', 'calendar', '#d9433d'), ('contact', 'person', '#2f73da'),
                ('rawphoto', 'camera', '#59657a'), ('cursor', 'cursor', '#5560d8'), ('texture', 'cube', '#7c51d8'), ('vector', 'curve', '#e8692a'), ('layered', 'layers', '#d9478a'), ('drawing', 'pentool', '#ec7a26'), ('uidesign', 'components', '#8a55e6'), ('palette', 'palette', '#b0733a'),
                ('music', 'note', '#d9478a'), ('lossless', 'wave', '#7c51d8'), ('audiobook', 'headphones', '#e8692a'), ('midi', 'staff', '#d9478a'), ('playlist', 'playlist', '#d9478a'), ('musicproject', 'mixer', '#59657a'), ('subtitles', 'captions', '#7c51d8'), ('videoproject', 'timeline', '#d9433d'),
                ('discimage', 'disc', '#5560d8'), ('virtualdisk', 'machines', '#59657a'), ('installer', 'box', '#2f73da'), ('linuxpackage', 'penguin', '#d6862a'), ('macpackage', 'apple', '#7f8b9f'), ('androidpackage', 'droid', '#319a55'), ('extension', 'puzzle', '#1f9c8a'), ('package', 'box', '#b0733a'), ('pack', 'box', '#94a1b4'),
                ('library', 'gear', '#67768c'), ('compiled', 'chip', '#59657a'), ('web', 'globe', '#e8692a'), ('shader', 'cube', '#d9478a'), ('sql', 'database', '#d9478a'), ('projectfile', 'diagram', '#8a55e6'), ('patch', 'patch', '#ec7a26'),
                ('json', 'braces', '#d29016'), ('xml', 'angles', '#e8692a'), ('yaml', 'sliders', '#67768c'), ('settings', 'gear', '#8794a6'), ('registry', 'blocks', '#1f9c8a'), ('lock', 'lock', '#d6962a'), ('key', 'key', '#d6962a'), ('passwords', 'vault', '#59657a'), ('certificate', 'seal', '#d6962a'), ('encrypted', 'shield', '#1f8f80'), ('checksum', 'hash', '#319a55'),
                ('model', 'cube', '#7c51d8'), ('scene', 'cube', '#ec7a26'), ('cad', 'ruler', '#1f9382'), ('print3d', 'nozzle', '#ec7a26'), ('circuit', 'circuit', '#23985a'), ('map', 'pin', '#d9433d'), ('cartridge', 'cartridge', '#67768c'), ('gamedata', 'gamepad', '#6a43cc'), ('savegame', 'save', '#7c51d8'), ('aimodel', 'robot', '#1f9c8a'),
                ('link', 'link', '#2f8fe0'), ('remote', 'remote', '#2f73da'), ('download', 'download', '#23985a'), ('torrent', 'magnet', '#d9433d'), ('backup', 'backup', '#a5703f'), ('temporary', 'hourglass', '#94a1b4'), ('crash', 'bug', '#d9433d'), ('help', 'question', '#2f73da'), ('theme', 'brush', '#d9478a'),
                ('translation', 'language', '#2f73da'), ('template', 'template', '#1f9c8a'), ('feed', 'feed', '#e8692a'), ('request', 'arrows', '#7c51d8'), ('agent', 'robot', '#1f9c8a'), ('agent-claude', 'robot', '#d97046'), ('agent-gemini', 'robot', '#4a7ff0'), ('agent-openai', 'robot', '#4a5568'), ('agent-cursor', 'cursor', '#59657a'), ('agent-copilot', 'robot', '#8a55e6'), ('modelfile', 'robot', '#23a08e'),
                ('story', 'components', '#e8558a'), ('typedef', 'code', '#2f73da'), ('kubernetes', 'wheel', '#2f6fe0'), ('webserver', 'server', '#319a55'), ('unit', 'power', '#67768c'), ('test', 'flask', '#319a55'), ('people', 'people', '#2f73da'), ('funding', 'heart', '#e0508a'), ('security', 'shield', '#d9433d'),
                ('howto', 'wrench', '#59657a'), ('design', 'diagram', '#5560d8'), ('issue', 'bug', '#d9433d'), ('quality', 'gauge', '#319a55'), ('update', 'history', '#1f9c8a'), ('docsite', 'book', '#5560d8'), ('hosts', 'globe', '#1f9c8a'), ('startfile', 'power', '#59657a'), ('workspace', 'sliders', '#2f73da'),
                ('todo', 'checklist', '#319a55'), ('version', 'star', '#e8692a'), ('ci', 'rocket', '#319a55'), ('hosting', 'cloud', '#5560d8'), ('website', 'search', '#2f73da'), ('systemfile', 'gear', '#94a1b4'),
                ('docker', 'containers', '#2795d3'), ('git', 'branch', '#e2572f'), ('build', 'hammer', '#67768c'), ('readme', 'book', '#2f73da'), ('changelog', 'history', '#2f73da')):
    leaf(k, m, c)

# ------------------------------------------------------------ the ones with more on them

I['onenote'] = page('#7c3fc8', text('N', 31.500, 41, 24, 24, '#7434bd') )
SMALL['onenote'] = little('#7c3fc8', text('N', 31.500, 42, 30, 28, '#7434bd'))
KEYED = "<circle cx='43' cy='47' r='11' fill='#fff'/>"
I['access'] = page('#b83a55', put('database', 28, 40, 27, '#b83a55', '#fff') + KEYED + put('key', 43, 47, 17, '#7d2338', '#fff'))
SMALL['access'] = little('#b83a55', put('database', 31.500, 41, 36, '#b83a55', '#fff'))


def grid(c, mark):
    return page(c, f"<rect x='13' y='27' width='37' height='27' rx='1.500' fill='#fff' stroke='{c}' stroke-width='2.400'/><path d='M13 27h37v8H13z' fill='{c}'/><path d='M25.500 27v27M38 27v27M13 44.500h37' stroke='{c}' stroke-width='2.200'/>" + (f"<rect x='38' y='44.500' width='12' height='9.500' fill='{lighter(c, .5)}'/>" if mark else '')), \
        little(c, f"<rect x='12' y='28' width='39' height='27' rx='2' fill='#fff' stroke='{c}' stroke-width='4'/><path d='M12 28h39v9H12z' fill='{c}'/><path d='M31.500 28v27M12 46h39' stroke='{c}' stroke-width='4'/>")


I['excel'], SMALL['excel'] = grid('#1f9355', True)
I['csv'], SMALL['csv'] = grid('#7c8a9e', False)
PIE = "<circle cx='28' cy='41' r='13' fill='#ec6a22'/><path d='M31 38V25a13 13 0 0 1 13 13z' fill='#ffb27a' stroke='#fff' stroke-width='1.500'/>"
I['powerpoint'], SMALL['powerpoint'] = page('#ec6a22', PIE), little('#ec6a22', "<circle cx='29' cy='42' r='15.500' fill='#ec6a22'/><path d='M32 39V24a15.500 15.500 0 0 1 15.500 15z' fill='#ffa468' stroke='#fff' stroke-width='2.400'/>")
I['pagelayout'] = page('#d9478a', "<rect x='14' y='26' width='16' height='14' rx='1.500' fill='#e87fb0'/>" + line('M15 16h12', '#d9478a', 5) + line('M36 28h12M36 34h12M36 40h12M15.500 46.500h14M15.500 52.500h14M36 46.500h12M36 52.500h7', '#aab4c2', 2.800))
SMALL['pagelayout'] = little('#d9478a', "<rect x='13' y='28' width='17' height='14' rx='2' fill='#d9478a'/>" + line('M38 30h9M38 40h9M16 51h31', '#7c899b', 5))


def picture(more=''):
    return page('#d3dae4', "<path d='M12.500 7.500h24v9a5 5 0 0 0 5 5h9V52a4.500 4.500 0 0 1-4.500 4.500H17A4.500 4.500 0 0 1 12.500 52z' fill='url(#s)'/><circle cx='23' cy='21' r='5' fill='#fff3c4'/><path d='M12.500 46L25 31l9 10.500 6-6L50.500 47v5a4.500 4.500 0 0 1-4.500 4.500H17a4.500 4.500 0 0 1-4.500-4.500z' fill='#2f8f63'/><path d='M12.500 51c9-3.500 15 1.500 22-.5s10-1.500 16 0v1.500a4.500 4.500 0 0 1-4.500 4.500H17a4.500 4.500 0 0 1-4.500-4.500z' fill='#1c6a78'/>" + more, defs=grad('s', '#3f9cf0', '#c2e8ff')), \
        little('#aeb9c8', "<path d='M11 8h25v11a5 5 0 0 0 5 5h11v29a3 3 0 0 1-3 3H14a3 3 0 0 1-3-3z' fill='url(#s)'/><circle cx='23' cy='21' r='5.500' fill='#fff3c4'/><path d='M11 47l14-16 10 12 6-6 11 11v5a3 3 0 0 1-3 3H14a3 3 0 0 1-3-3z' fill='#2c8a60'/>" + more, defs=grad('s', '#3f9cf0', '#bfe6ff'))


I['photo'], SMALL['photo'] = picture()
I['gif'], SMALL['gif'] = picture("<circle cx='31.500' cy='39' r='11' fill='#20242d' opacity='.75'/><path d='M28 32.500v13l10.500-6.500z' fill='#fff'/>")
HOLES = ''.join(f"<rect x='{x}' y='{y}' width='4' height='5' rx='1.200' fill='#fff' opacity='.85'/>" for x, ys in ((10.5, (9, 18, 27, 36, 45, 53)), (48.5, (27, 36, 45, 53))) for y in ys)
dark('video', '#e0405c', HOLES + "<path d='M24.500 29v17.500a1.600 1.600 0 0 0 2.500 1.400l13.700-8.800a1.600 1.600 0 0 0 0-2.700L27 27.600a1.600 1.600 0 0 0-2.500 1.400z' fill='#fff'/>", "<path d='M22 27v27l23-13.500z' fill='#ff7f90'/>")
SCRIPT = lambda w, x, y, k: line(f'M{x} {y}l{9 * k} {8 * k}-{9 * k} {8 * k}M{x + 15 * k} {y + 17 * k}h{13 * k}', '#6be3a2', w)
dark('script', '#35b06b', SCRIPT(4.4, 17, 30, 1), SCRIPT(6.5, 15, 28, 1.18))
dark('binary', '#8794a6', put('binary', 31.500, 41, 32, '#dfe5ee', '#3a4152', '#93a0b3'), put('binary', 31.500, 41, 40, '#eef1f6', '#3a4152', '#a9b5c6'))
I['program'] = page('#2f6fe8', "<rect x='13' y='28' width='37' height='26' rx='3.500' fill='#3a78ee'/><path d='M13 31.500a3.500 3.500 0 0 1 3.500-3.500h30a3.500 3.500 0 0 1 3.500 3.500V36H13z' fill='#1c459f'/><circle cx='17.500' cy='32' r='1.400' fill='#fff'/><circle cx='22' cy='32' r='1.400' fill='#fff'/>" + line('M19 43h13M19 48.500h8', '#fff'))
SMALL['program'] = little('#2f6fe8', "<rect x='11' y='28' width='41' height='28' rx='4' fill='#3a78ee'/><path d='M11 32a4 4 0 0 1 4-4h33a4 4 0 0 1 4 4v5H11z' fill='#173c8d'/>" + line('M19 46.500h16', '#fff', 5.500))
for k, c in (('zip', '#d9992a'), ('7z', '#1f9c8a'), ('rar', '#8656cf'), ('tar', '#9c6840'), ('gz', '#e8692a'), ('bz', '#d9433d'), ('xz', '#b03a5e'), ('zst', '#2f73da'), ('lz', '#319a55'), ('cab', '#67768c')):
    I[k] = page(c, ''.join(f"<rect x='{20.5 if i % 2 else 26}' y='{4 + i * 4.6}' width='5.500' height='3' rx='.9' fill='{darker(c, .3)}'/>" for i in range(7)) + "<rect x='19.500' y='36' width='13' height='18' rx='4' fill='url(#p)'/>" + f"<rect x='24' y='45' width='4' height='5.500' rx='1.500' fill='{darker(c, .5)}'/>", defs=grad('p', lighter(c, .2), darker(c, .08)))
    SMALL[k] = little(c, ''.join(f"<rect x='{17 if i % 2 else 25}' y='{5 + i * 7}' width='8' height='4.500' fill='{darker(c, .3)}'/>" for i in range(4)) + f"<rect x='15' y='34' width='20' height='22' rx='5' fill='{c}'/><rect x='22.500' y='45' width='5' height='7' rx='1.500' fill='#fff'/>")
I['font'], SMALL['font'] = page('#7c51d8', text('Aa', 31.500, 41, 36, 24, '#5a35ab')), little('#7c51d8', text('Aa', 31.500, 42, 42, 28, '#5a35ab'))
for k, (letters, c, _) in languages(HERE + '/../languages.txt').items():
    ink = darker(c, .22)
    I[k] = page(c, line('M14.500 16h11', lighter(c, .25), 3.400) + word(letters, 31.500, 50.500, 36, 33, ink))
    SMALL[k] = little(c, word(SHORT.get(letters, letters), 31.500, 52, 42, 41, ink))
for k, (letters, c, _) in languages(HERE + '/../tools.txt', 'tool-').items():
    ink = darker(c, .42)
    I[k] = page(c, cog(20.500, 17.500, 8.500, '#8794a6', '#f8fafc', 8) + word(letters, 31.500, 49.500, 36, 33, ink))
    SMALL[k] = little(c, word(letters, 31.500, 52, 42, 41, ink))
I['textpack'] = page('#2f73da', put('box', 27.500, 36.500, 30, '#2f73da', '#fff') + "<rect x='26' y='39' width='26' height='17' rx='3' fill='#fff' stroke='#2f73da' stroke-width='2'/>" + put('markdown', 39, 47.500, 17, darker('#2f73da', .15), '#fff'))
SMALL['textpack'] = little('#2f73da', put('box', 31.500, 41, 37, '#2766c8', '#fbfcfe'))
I['unknown'], SMALL['unknown'] = page('#c3ccd8', ''), little('#aeb9c8', '')
I['blank'], SMALL['blank'] = page('#c3ccd8', line('M14.500 30h34M14.500 40h34M14.500 50h20', '#c3ccd8', 3.200)), little('#aeb9c8', line('M16 34h31M16 46h18', '#aeb9c8', 5.500))
I.update(badges())
