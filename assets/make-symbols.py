"""Generate the monitor's small alpha masks with Pillow and PyMuPDF (artwork only).
Provider silhouettes from https://github.com/lobehub/lobe-icons, see icons/LICENSE.
"""
import math
from pathlib import Path

import pymupdf
from PIL import Image, ImageDraw

OUT = Path(__file__).parent
D = 12
N = 24 * D


def provider(name):
    svg = (OUT / 'icons' / (name + '.svg')).read_text(encoding='utf-8')
    svg = svg.replace('1em', '24').replace('currentColor', 'white')
    with pymupdf.open(stream=svg.encode(), filetype='svg') as doc:
        px = doc[0].get_pixmap(matrix=pymupdf.Matrix(D, D), alpha=True)
        return Image.frombytes('RGBA', (px.width, px.height), px.samples).getchannel('A')


def mask(name):
    im = Image.new('L', (N, N))
    d = ImageDraw.Draw(im)

    def line(points, width):
        coords = [(round(x * D), round(y * D)) for x, y in points]
        w = int(width * D)
        d.line(coords, fill=255, width=w, joint='curve')
        for x, y in [coords[0], coords[-1]]:
            d.ellipse((x-w/2, y-w/2, x+w/2, y+w/2), 255)

    def arc(r, start, end, w):
        line([(12+r*math.cos(math.radians(i)), 12+r*math.sin(math.radians(i)))
              for i in range(start, end+1)], w)

    if name in ['codex', 'claude', 'antigravity']:
        return provider(name)
    if name == 'proxy':
        for flip in [False, True]:
            def path(points):
                line([(24-x, 24-y) if flip else (x,y) for x,y in points], 2.3)
            path([(2.5, 9), (5.5, 6), (20, 6)])
            path([(15.7, 1.8), (20, 6), (15.7, 10.2)])
    if name == 'signal':
        for i,(a,b) in enumerate([(10,15),(6,18),(2,14),(10,22),(6,18),(9,14)]):
            x = 2.3 + 3.9*i
            line([(x-0.7,b),(x+0.7,a)], 2.65)
    if name == 'broadcast':
        for start in [-41,139]:
            for r in [6,10]:
                arc(r,start,start+82,2.15)
        d.ellipse([9.75*D,9.75*D,14.25*D,14.25*D],255)
    if name == 'refresh':
        arc(8.2,10,321,2.1)
        line([(18.4,2),(18.4,7),(13.3,7)],2.1)
    if name == 'time':
        arc(9.3,0,360,1.9)
        line([(12,6.5),(12,12),(15.5,14)],1.9)
    if name == 'close':
        line([(5,5),(19,19)],1.8)
        line([(5,19),(19,5)],1.8)
    if name == 'minimize':
        line([(4,12),(20,12)],1.8)
    if name == 'ready':
        d.ellipse([D*4,D*4,D*20,D*20],255)
    if name == 'skip':
        line([(5,12),(19,12)],3.3)
    if name == 'done':
        line([(3,12),(9,18),(21,5)],3)
    return im


if __name__ == '__main__':
    symbols = ['codex','proxy','claude','antigravity','signal','broadcast','refresh',
               'time','close','minimize','ready','skip','done']
    # Keep this ordering in sync with Mark in src/notice.rs.
    with (OUT / 'marks.bin').open('wb') as out:
        for i,name in enumerate(symbols):
            size = 56 if i < 5 else 36
            out.write(mask(name).resize((size,size),Image.Resampling.LANCZOS).tobytes())

