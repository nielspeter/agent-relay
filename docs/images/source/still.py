"""Writes one moment of an animated picture as a still picture with a play button.

Run it with: python3 still.py ../workers.svg ../workers-still.svg 31.7 "One agent leads, the others work."
"""
import sys
import xml.etree.ElementTree as ET

SVG = '{http://www.w3.org/2000/svg}'
ET.register_namespace('', SVG[1:-1])
path, out, at, text = sys.argv[1], sys.argv[2], float(sys.argv[3]), sys.argv[4]

def value(a):
    times = [float(t) * float(a.get('dur')[:-1]) for t in a.get('keyTimes').split(';')]
    values = a.get('values').split(';')
    i = max(i for i, t in enumerate(times) if t <= at)
    if a.get('calcMode') == 'discrete' or i == len(times) - 1 or values[i] == values[i + 1]: return values[i]
    part = (at - times[i]) / (times[i + 1] - times[i])
    return ' '.join(f'{float(x) + (float(y) - float(x)) * part:g}' for x, y in zip(values[i].split(), values[i + 1].split()))

def freeze(e):
    for child in list(e):
        if child.tag in (SVG + 'animate', SVG + 'animateTransform'):
            v = value(child)
            e.set(child.get('attributeName'), f'translate({v})' if child.tag.endswith('Transform') else v)
            e.remove(child)
    for child in list(e):
        freeze(child)
        if child.get('opacity') == '0': e.remove(child)
    if e.get('class') == 'c': e.text = text

root = ET.parse(path).getroot()
freeze(root)
button = ('<g xmlns="http://www.w3.org/2000/svg"><circle cx="415" cy="232" r="40" fill="#e6edf3"/>'
          '<path d="M403 211l34 21-34 21z" fill="#0d1117"/><text x="415" y="298" class="n" text-anchor="middle">Play</text></g>')
root.append(ET.fromstring(button))
ET.ElementTree(root).write(out, encoding='unicode')
