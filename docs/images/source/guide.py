"""Writes the animated guide. All times are in seconds.

Run it with: python3 guide.py ../guide.svg"""
import sys
import common
from common import *
S1, S2, S3, S4, S5, S6, S7, S8, S9 = .2, 7.6, 14.2, 21.6, 28.2, 34.8, 40.4, 46.7, 51.6
start(56.5, 'Agent Relay lets your coding agents talk to each other. Install it with Homebrew or the script, tell one agent to set it up, and register a second one. They ask each other questions. Then more agents join, also on a Linux PC and another Mac, and they share the work.', once=True)

# 1. What it is: a MacBook and a PC with agents on their screens
def mini(x, y, w, h, tool, seed):
    g = f'<rect x="{x}" y="{y}" width="{w}" height="{h}" rx="6" fill="#161b22" stroke="{tool}" stroke-opacity=".7" stroke-width="1.3"/><text x="{x+10}" y="{y+19}" style="font-size:12px;fill:{tool}">{"Codex" if tool == CODEX else "Claude Code"}</text>'
    for i, part in enumerate(((.55, .75, .4, .65, .3, .6), (.7, .35, .6, .5, .75, .4), (.45, .65, .7, .35, .55, .7))[seed]):
        ly = y + 32 + i * 17
        if ly < y + h - 10: g += f'<rect x="{x+10}" y="{ly}" width="0" height="6" rx="3" fill="#30363d">{anim("width", [(S1 + .5 + i * .8 + seed * .3, 0), (S1 + 1.2 + i * .8 + seed * .3, num((w - 20) * part))])}</rect>'
    return g
mac = ('<rect x="90" y="150" width="340" height="222" rx="13" fill="#3a424d"/><rect x="100" y="160" width="320" height="202" rx="5" fill="#0a0d12"/>'
       '<path d="M56 372H464L450 391Q447 395 440 395H80Q73 395 70 391Z" fill="#4b5563"/><path d="M222 372h76q-2 8 -10 8h-56q-8 0 -10 -8z" fill="#3a424d"/>'
       + mini(110, 178, 144, 168, CLAUDE, 0) + mini(266, 178, 144, 168, CODEX, 1) + '<text x="260" y="426" class="h" text-anchor="middle">MacBook</text>')
pc = ('<rect x="560" y="150" width="270" height="196" rx="9" fill="#3a424d"/><rect x="569" y="159" width="252" height="178" rx="4" fill="#0a0d12"/>'
      '<path d="M678 346h34l5 36h-44z" fill="#333b45"/><rect x="640" y="382" width="110" height="13" rx="5" fill="#4b5563"/>'
      '<rect x="848" y="186" width="68" height="209" rx="6" fill="#3a424d"/><rect x="858" y="198" width="48" height="8" rx="2" fill="#22272e"/><rect x="858" y="212" width="48" height="8" rx="2" fill="#22272e"/><circle cx="882" cy="246" r="6" fill="#22272e" stroke="#3fb950" stroke-width="2"/>'
      + ''.join(f'<rect x="860" y="{y}" width="44" height="4" rx="2" fill="#22272e"/>' for y in range(312, 380, 11))
      + mini(578, 176, 112, 150, CODEX, 2) + mini(700, 176, 112, 150, CLAUDE, 0) + '<text x="738" y="426" class="h" text-anchor="middle">Linux PC</text>')
one, t = typed(0, 66, 'Agent Relay lets your coding agents talk to each other.', 26, S1 + .3, 26, 'font-weight:600', True)
two, t = typed(0, 104, 'Claude Code and Codex. On one computer, or on many.', 19, t + .2, 32, 'fill:#8b949e', True)
scene(S1, S2 - .4, mac, pc, one, two,
      bubble(S1 + 1.6, (182, 262), (338, 262), BLUE, ['Check my', 'commit'], .8),
      bubble(S1 + 3.0, (338, 262), (634, 250), BLUE, ['Run the', 'tests'], .9, (495, 256)),
      bubble(S1 + 4.9, (634, 250), (338, 262), GREEN, ['All pass'], 1.0, (495, 256)))

# 2. Install it
brew, t = typed(X + 24, 156, 'brew install nielspeter/tap/agent-relay', 15.2, S2 + .5)
o1 = line(X, 186, '==&gt; Installing agent-relay from nielspeter/tap', t + .3, 15.2, '#8b949e', False)
t += .9
curl, t2 = typed(X + 24, 290, 'curl -fsSL https://raw.githubusercontent.com/nielspeter/agent-relay/main/install.sh | sh', 15.2, t + .2, 52)
scene(S2, S3 - .4, window('Terminal'), f'<text x="{X}" y="126" class="s"># with Homebrew</text><text x="{X}" y="156" style="font-size:15.2px;fill:#56d364">$</text>', brew, o1,
      line(X, 260, '# or with the script', t, 14, '#8b949e'), line(X, 290, '$', t, 15.2, '#56d364'), curl,
      line(X, 320, 'Installed /Users/me/.local/bin/relay', t2 + .5, 15.2, '#8b949e'))

# 3 and 4. Two agents in their terminals
terminal(S3, S4 - .4, CLAUDE,
    ['Set up Agent Relay on this machine and register this session as reviewer.', 'Follow https://github.com/nielspeter/agent-relay/blob/main/docs/agent-setup.md'], 52,
    [('Bash(relay agents)', SOFT), ('relay - relay_register (MCP)(name: "reviewer")', SOFT), ('Done. I am registered as reviewer@macbook.', '#e6edf3')])
terminal(S4, S5 - .4, CODEX,
    ['Register this session with relay as backend.', 'Then ask reviewer to check my last commit.'], 40,
    [('Called relay.relay_register({"name":"backend"})', SOFT), ('Registered as backend@macbook.', '#e6edf3'), ('Called relay.relay_ask({"address":"reviewer", ...})', SOFT)])

# 5. One agent wakes the other
def side(x, tool, name, lines):
    g = panel(x, 50, 432, 356, f'{"Codex" if tool == CODEX else "Claude Code"} - {name}') + head(x + 22, 102, tool, 15)
    for i, (t, text, mark, fill) in enumerate(lines):
        y = 140 + i * 34
        if not mark: g += line(x + 22, y, '›', t, 15, '#8b949e', False)
        if mark: g += dot(x + 27, y - 5, t, mark)
        g += line(x + 42, y, text, t, 15, fill)
    return g
a5 = S5 + 1.0
scene(S5, S6 - .4,
      side(30, CODEX, 'backend', [(S5, 'Ask reviewer to check my last commit', '', '#8b949e'), (S5 + .4, 'Called relay.relay_ask', '#56d364', SOFT), (a5 + 4.4, 'reviewer found one bug, in line 42', '#e6edf3', '#e6edf3'), (a5 + 4.7, 'Fixing it now', '#56d364', '#56d364')]),
      side(498, CLAUDE, 'reviewer', [(a5 + 1.5, 'Message from backend@macbook', '#58a6ff', '#58a6ff'), (a5 + 1.9, 'Bash(git show)', '#56d364', SOFT), (a5 + 2.4, 'relay - relay_reply (MCP)', '#56d364', SOFT)]),
      bubble(a5 - .3, (246, 330), (714, 330), BLUE, ['Check my', 'last commit'], .9),
      bubble(a5 + 2.6, (714, 330), (246, 330), GREEN, ['One bug,', 'line 42'], .9))

# 6 to 9. The network
LOCAL = {'backend': (30, 58, CODEX, S6 + .1), 'reviewer': (348, 58, CLAUDE, S6 + .1), 'frontend': (30, 332, CLAUDE, S6 + .7), 'docs': (348, 332, CODEX, S6 + 1.0)}
FAR = {'deploy': (744, 58, CODEX, S8 - 1.5), 'tests': (744, 332, CLAUDE, S8 - 1.1)}
NODES = LOCAL | FAR
def mid(n): return NODES[n][0] + W / 2, NODES[n][1] + H / 2
MSGS = [  # start, from, to, colour, lines, seconds to read
    (S6 + 1.3, 'frontend', 'backend', BLUE, ['Why is total', 'a string?'], 1.2),
    (S6 + 1.6, 'reviewer', 'docs', BLUE, ['Example 3', 'is outdated'], 1.2),
    (S6 + 3.4, 'backend', 'frontend', GREEN, ['To keep the', 'cents exact'], 1.2),
    (S6 + 3.7, 'docs', 'reviewer', GREEN, ['Fixed'], .9),
    (S8 + .1, 'reviewer', 'deploy', BLUE, ['Is version 2', 'live?'], 1.3),
    (S8 + .1, 'reviewer', 'tests', BLUE, ['Run the', 'Mac tests'], 1.3),
    (S8 + .1, 'backend', 'frontend', BLUE, ['Use the', 'new API'], 1.3),
    (S8 + 2.6, 'deploy', 'reviewer', GREEN, ['Yes, since', 'this morning'], 1.3),
    (S8 + 2.8, 'tests', 'reviewer', GREEN, ['All 212 pass'], 1.2),
    (S8 + 2.7, 'frontend', 'backend', GREEN, ['Done'], 1.2),
]
states, arrivals = {n: [] for n in NODES}, {n: [] for n in NODES}
bubbles = {True: [], False: []}
for t0, a, b, color, lines, read in MSGS:
    t3 = t0 + 2 * MOVE + read
    arrivals[b].append((t3, color))
    if color == BLUE: states[b].append((t3, 'working'))
    else: states[a].append((t3, 'idle'))
    bubbles[b in LOCAL and a in LOCAL].append(bubble(t0, mid(a), mid(b), color, lines, read))
for n in NODES: states[n] = [s for s in sorted(states[n]) if s[0] < S9] + [(S9 + .1, 'working')]

def links(pairs, at):
    d = ''.join('M%g %gL%g %g' % (*mid(a), *mid(b)) for a, b in pairs)
    return f'<path d="{d}" fill="none" stroke="#30363d" stroke-width="1.5">{show(at, common.END)}</path>'
FIRST = [('backend', 'reviewer')]
MORE = [('reviewer', 'docs'), ('docs', 'frontend'), ('frontend', 'backend'), ('reviewer', 'frontend'), ('backend', 'docs')]
WIDE = [('reviewer', 'deploy'), ('reviewer', 'tests'), ('docs', 'deploy'), ('docs', 'tests'), ('deploy', 'tests')]
# One computer stands in the middle first, and moves aside for the others.
slide = anim('transform', [(S7, '202 0'), (S7 + .8, '0 0')], 'animateTransform', ' type="translate"', 'ease')
add(f'<g>{slide}{machine(16, 16, 524, 420, "MacBook", S6)}{links(FIRST, S6 + .2)}{links(MORE, S6 + 1.1)}</g>')
add(machine(704, 16, 240, 200, 'Linux PC', S8 - 1.8) + machine(704, 236, 240, 200, 'Mac mini', S8 - 1.4) + links(WIDE, S8 - .6))
add(f'<text x="622" y="43" class="h" text-anchor="middle">SSH{show(S8 - .6, common.END)}</text>')
k = 0
for r in range(3):  # small messages on every line, both ways
    for a, b in FIRST + MORE + WIDE:
        a, b = (a, b) if (k + r) % 2 else (b, a)
        t0 = S9 + .1 + r * 1.2 + (k * 5 % 11) * .1
        add(f'<circle r="7" fill="{"#58a6ff" if k % 3 else "#3fb950"}" opacity="0">{show(t0, t0 + 1.0, .1)}' + anim('transform', [(t0, '%g %g' % mid(a)), (t0 + 1.1, '%g %g' % mid(b))], 'animateTransform', ' type="translate"') + '</circle>')
        k += 1
add(''.join(bubbles[False]))
add(f'<g>{slide}' + ''.join(bubbles[True]) + ''.join(node(n, *v, states[n], arrivals[n]) for n, v in LOCAL.items()) + '</g>')
add(''.join(node(n, *v, states[n], arrivals[n]) for n, v in FAR.items()))

parts, t = [], S7 + 1.3
for i, line in enumerate(['Connect Agent Relay to my', 'other machine. I can reach', 'it with ssh linux.']):
    svg, t = typed(600, 226 + i * 27, line, 16, t, 38)
    parts.append(svg)
scene(S7 + .9, S8 - 2.1, panel(568, 166, 368, 132, 'Claude Code'), '<text x="584" y="226" style="font-size:16px;fill:#8b949e">&gt;</text>'.replace('584', '582'), *parts)

for a, b, text in [(S2, S3, 'Install it on a Mac or Linux.'), (S3, S4, 'Then tell your agent to set it up.'), (S4, S5, 'Open a second agent, and let them talk.'), (S5, S6, 'One agent wakes the other.'), (S6, S7, 'Add as many agents as you like.'), (S7, S8, 'Add your other machines.'), (S8, S9, 'They share the work, on any machine.')]:
    caption(a, b, text)
add(f'<g>{show(S9 + .1, common.END)}<text x="480" y="474" class="c">One network for all your agents.</text><text x="480" y="502" class="s" text-anchor="middle">github.com/nielspeter/agent-relay</text></g>')
finish(sys.argv[1])
