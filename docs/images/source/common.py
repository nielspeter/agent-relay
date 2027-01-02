"""Drawing helpers for the two animated pictures. All times are in seconds."""
OUT, CLIPS = [], [0]
add = OUT.append
BLUE, GREEN, AMBER = '#1f6feb', '#238636', '#9e6a03'
CLAUDE, CODEX = '#ffa657', '#d2a8ff'
SOFT = '#b1bac4'
CW = .602  # width of one character, for a font size of 1
T = END = 0
REPEAT = 'repeatCount="indefinite"'
X, TOP, BOX = 64, 52, 356  # left edge of the text, and the window

def start(length, title, once=False):
    """With `once`, the picture plays one time and stops at its last moment."""
    global T, END, REPEAT
    T, END = length, length if once else length - .5
    if once: REPEAT = 'repeatCount="1" fill="freeze"'
    add('<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 960 520" width="960" height="520" role="img" aria-labelledby="t">')
    add(f'<title id="t">{title}</title>')
    add('<style>text{font:15px ui-monospace,SFMono-Regular,Menlo,Consolas,"DejaVu Sans Mono",monospace}.h{fill:#8b949e}.n{fill:#e6edf3;font-weight:600;font-size:18px}.s{fill:#8b949e;font-size:14px}.m{fill:#fff;text-anchor:middle}.c,.l{fill:#e6edf3;font:600 27px system-ui,-apple-system,"Segoe UI",Helvetica,Arial,sans-serif}.c{text-anchor:middle}</style>')
    add('<rect x="1" y="1" width="958" height="518" rx="14" fill="#0d1117" stroke="#30363d" stroke-width="1.5"/>')

def finish(path):
    add('</svg>')
    open(path, 'w').write('\n'.join(OUT) + '\n')

def num(v): return f'{v:.5f}'.rstrip('0').rstrip('.') or '0'

def anim(attr, pts, tag='animate', extra='', mode=''):
    pts = sorted(pts, key=lambda p: p[0])
    if pts[0][0] > 0: pts.insert(0, (0, pts[0][1]))
    if pts[-1][0] < T: pts.append((T, pts[-1][1]))
    ease = ''
    if mode == 'ease': ease = ' calcMode="spline" keySplines="' + ';'.join(['.4 0 .2 1'] * (len(pts) - 1)) + '"'
    if mode == 'step': ease = ' calcMode="discrete"'
    return (f'<{tag} attributeName="{attr}"{extra} dur="{T:g}s" {REPEAT}{ease} '
            f'keyTimes="{";".join(num(t / T) for t, _ in pts)}" values="{";".join(str(v) for _, v in pts)}"/>')

def show(a, b, f=.25):
    end = [] if b >= T else [(b, 1), (min(b + f, T), 0)]
    return anim('opacity', [(a, 0), (a + f, 1)] + end)

def typed(x, y, text, size, t0, cps=34, style='', centre=False):
    """Text that appears letter by letter. Returns the SVG and the end time."""
    CLIPS[0] += 1
    w, n, k = CW * size, len(text), CLIPS[0]
    if centre: x = (960 - n * w) / 2
    steps = [(t0 + i / cps, num(round(i * w, 1))) for i in range(n + 1)]
    end = t0 + n / cps
    cursor = anim('x', [(t, num(round(x + float(v), 1))) for t, v in steps], mode='step')
    esc = text.replace('&', '&amp;')
    return (f'<clipPath id="k{k}"><rect x="{x:g}" y="{y-size:g}" width="0" height="{size*1.5:g}">{anim("width", steps, mode="step")}</rect></clipPath>'
            f'<text x="{x:g}" y="{y}" textLength="{n*w:.1f}" clip-path="url(#k{k})" style="font-size:{size}px;fill:#e6edf3;{style}">{esc}</text>'
            f'<rect x="{x:g}" y="{y-size*.85:g}" width="{w*.9:.1f}" height="{size*1.1:g}" fill="#8b949e" opacity="0">{cursor}{anim("opacity", [(t0 - .01, 0), (t0, 1), (end + .25, 1), (end + .26, 0)], mode="step")}</rect>', end)

def panel(x, y, w, h, title):
    dots = ''.join(f'<circle cx="{x+20+i*16}" cy="{y+17}" r="5" fill="{c}"/>' for i, c in enumerate(('#ff5f57', '#febc2e', '#28c840')))
    return f'<rect x="{x}" y="{y}" width="{w}" height="{h}" rx="10" fill="#161b22" stroke="#30363d" stroke-width="1.5"/>{dots}<text x="{x+76}" y="{y+22}" class="s">{title}</text>'

def scene(a, b, *parts): add(f'<g opacity="0">{show(a, b)}{"".join(parts)}</g>')
def caption(a, b, text): add(f'<text x="480" y="486" class="c" opacity="0">{text}{show(a + .1, b - .25)}</text>')

W, H = 178, 88
STATES = (('idle', '#8b949e', '#8b949e'), ('working', '#56d364', '#3fb950'), ('waits for you', '#e3b341', '#e3b341'),
          ('pull request', '#79c0ff', '#58a6ff'), ('merged', '#d2a8ff', '#a371f7'))
def node(name, x, y, tool, at, states, arrivals=(), gone=None):
    g = f'<g>{show(at, gone or END) if at else ""}<rect x="{x}" y="{y}" width="{W}" height="{H}" rx="9" fill="#161b22" stroke="{tool}" stroke-opacity=".7" stroke-width="1.5"/>'
    for t, c in arrivals:
        g += f'<rect x="{x}" y="{y}" width="{W}" height="{H}" rx="9" fill="none" stroke="{c}" stroke-width="4" opacity="0">{show(t - .1, t + .5, .15)}</rect>'
    g += f'<text x="{x+16}" y="{y+30}" class="n">{name}</text><text x="{x+16}" y="{y+50}" class="s">{"Codex" if tool == CODEX else "Claude Code"}</text>'
    used = {'idle', 'working'} | {v for _, v in states}
    for s, fill, dot in STATES:
        if s not in used: continue
        pts = [(0, int(s == 'idle'))]
        for t, v in states: pts += [(t, pts[-1][1]), (t + .15, int(v == s))]
        g += f'<g opacity="{int(s == "idle")}">{anim("opacity", pts)}<circle cx="{x+21}" cy="{y+67}" r="4.5" fill="{dot}"/><text x="{x+31}" y="{y+72}" class="s" style="fill:{fill}">{s}</text></g>'
    return g + '</g>'

def line(x, y, text, t, size=16, fill='#e6edf3', exact=True):
    """A line of output that is there at once."""
    length = f' textLength="{len(text)*CW*size:.1f}"' if exact else ''
    return f'<text x="{x}" y="{y}"{length} style="font-size:{size}px;fill:{fill}" opacity="0">{text}{show(t, END, .1)}</text>'
def dot(x, y, t, fill): return f'<circle cx="{x}" cy="{y}" r="4.5" fill="{fill}" opacity="0">{show(t, END, .1)}</circle>'

MOVE = .5
def bubble(t0, p1, p2, color, lines, read, centre=None):
    """A message that leaves p1, waits half way to be read, and arrives at p2."""
    at = lambda p: f'{p[0]:g} {p[1]:g}'
    t1, t2 = t0 + MOVE, t0 + MOVE + read
    w, h = max(map(len, lines)) * 9.1 + 24, 20 * len(lines) + 16
    half = at(centre or ((p1[0] + p2[0]) / 2, (p1[1] + p2[1]) / 2))
    g = f'<g opacity="0">{show(t0, t2 + MOVE - .1, .1)}<g>' + anim('transform', [(t0, at(p1)), (t1, half), (t2, half), (t2 + MOVE, at(p2))], 'animateTransform', ' type="translate"', 'ease')
    g += f'<rect x="{-w/2:g}" y="{-h/2:g}" width="{w:g}" height="{h}" rx="9" fill="{color}"/>'
    for i, text in enumerate(lines): g += f'<text class="m" y="{(i - (len(lines) - 1) / 2) * 20 + 5:g}">{text}</text>'
    return g + '</g></g>'

def head(x, y, tool, size=16):
    if tool == CODEX: return f'<text x="{x}" y="{y}" style="font-size:{size}px;fill:#e6edf3;font-weight:600"><tspan fill="#8b949e">&gt;_</tspan> OpenAI Codex</text>'
    return f'<text x="{x}" y="{y}" style="font-size:{size}px;fill:#e6edf3;font-weight:600"><tspan fill="#d97757">✻</tspan> Claude Code</text>'
def window(title): return panel(40, TOP, 880, BOX, title)
def terminal(a, b, tool, lines, cps, work):
    parts, t = [], a + .5
    for i, text in enumerate(lines):
        svg, t = typed(X + 24, 162 + i * 28, text, 17, t, cps)
        parts.append(svg)
        t += .08
    parts.append(f'<text x="{X}" y="162" style="font-size:17px;fill:#8b949e">{"›" if tool == CODEX else "&gt;"}</text>')
    t += .2
    top = 193 + 28 * len(lines)
    for i, (text, fill) in enumerate(work):
        parts += [dot(X + 5, top + i * 38, t, '#56d364' if fill == SOFT else '#e6edf3'), line(X + 24, top + 6 + i * 38, text, t, 17, fill)]
        t += .65
    scene(a, b, window('Codex' if tool == CODEX else 'Claude Code'), head(X, 116, tool, 18), *parts)
def machine(x, y, w, h, name, at):
    i, j = x + 18, y + 13
    icon = {'MacBook': f'<path d="M{i+3} {j+1}h16v11h-16zM{i} {j+15}h22" fill="none"/>',
            'Linux PC': f'<path d="M{i} {j}h14v10h-14zM{i+7} {j+10}v4M{i+3} {j+15}h8M{i+17} {j}h6v15h-6z" fill="none"/>',
            'Mac mini': f'<rect x="{i}" y="{j+5}" width="22" height="9" rx="3" fill="none"/>'}[name]
    return (f'<g>{show(at, END)}<rect x="{x}" y="{y}" width="{w}" height="{h}" rx="12" fill="#11161d" stroke="#30363d" stroke-width="1.5"/>'
            f'<g stroke="#8b949e" stroke-width="1.6" stroke-linejoin="round" stroke-linecap="round">{icon}</g><text x="{x+50}" y="{y+27}" class="h">{name}</text></g>')
