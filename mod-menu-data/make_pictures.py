"""Makes the Spawn vehicle cards' pictures: matches photos named like "001 '90 Annis Elegy.png"
(a number, an optional year, the maker and the name) to the vehicles in mod-menu-list.txt (by the
name shown, else the model name) and writes pictures\\<model>.bmp, 320x180 (a centred 16:9 crop),
which the mod menu shows on the cards. Writes pictures\\_matches.txt: which photo each vehicle got,
the vehicles without one and the photos not used.

Usage: python make_pictures.py "<folder of photos>" [more folders...]
Needs Pillow. Run it again after adding photos; it overwrites the pictures."""
import os
import re
import sys

from PIL import Image

HERE = os.path.dirname(os.path.abspath(__file__))
LIST = os.path.join(HERE, 'mod-menu-list.txt')
OUT = os.path.join(HERE, 'pictures')
SIZE = (320, 180)
YEAR = re.compile(r"^'(\d\d)\s+")


def compact(s):
    s = s.lower().replace('ü', 'u').replace('é', 'e')
    return re.sub(r'[^a-z0-9]', '', s)


def split_year(s):
    m = YEAR.match(s)
    return (m.group(1), s[m.end():]) if m else (None, s)


def photos(folders):
    out = []
    for folder in folders:
        for f in sorted(os.listdir(folder)):
            if not f.lower().endswith(('.png', '.jpg', '.jpeg', '.webp')):
                continue
            stem = os.path.splitext(f)[0]
            stem = re.sub(r'^\d+\s+', '', stem)  # the number in front
            year, rest = split_year(stem)
            out.append({'path': os.path.join(folder, f), 'year': year, 'rest': rest, 'key': compact(rest)})
    return out


def vehicles():
    out = []
    for line in open(LIST, encoding='utf-8'):
        parts = line.strip().split(None, 3)
        if len(parts) >= 3 and parts[0] == 'vehicle':
            model, label = parts[1], parts[3] if len(parts) > 3 else ''
            year, name = split_year(label)
            out.append({'model': model, 'label': label, 'year': year, 'name': name})
    return out


# Vehicles the game's text gives no name (or only the maker's): the photo's name to look for.
ALIASES = {
    'airbus': 'Airport Bus',
    'airgator': 'Airboat 09',
    'bfinjection4': 'Injection',
    'bombora': 'S23 CCS',
    'coach': 'Dashound',
    'forklift': 'Forklift',
    'polmav': 'Police Maverick',
    'schafter3': 'Schafter V12',
    'swamp': 'Swamp Blaster',
    'taco': 'Taco Van',
    'zion2': 'Zion Cabrio',
    'gauntlet4': 'Gauntlet Hellfire',
}


def pick(v, pool):
    """The photo whose name (maker and name) ends with the vehicle's name, the years agreeing;
    without a name shown, its alias or its model name (as it is, then without digits at the end)."""
    names = [compact(v['name'])] if v['name'] else []
    if v['model'] in ALIASES:
        names.insert(0, compact(ALIASES[v['model']]))
    names += [compact(v['model']), re.sub(r'\d+$', '', compact(v['model']))]
    for want in names:
        if len(want) < 3 or want in ('trailer',):  # too general to pick a photo by
            continue
        hits = [p for p in pool if p['key'].endswith(want)]
        if not hits:
            continue
        same = [p for p in hits if p['year'] == v['year']]
        if same:
            hits = same
        elif v['year'] is not None:
            continue  # the list says a year the photos do not have
        # The closest name: the least in front of it (the maker alone).
        hits.sort(key=lambda p: len(p['key']))
        return hits[0]
    return None


def save(src, dst):
    im = Image.open(src).convert('RGB')
    w, h = im.size
    want = SIZE[0] / SIZE[1]
    if w / h > want:
        cw = int(h * want)
        im = im.crop(((w - cw) // 2, 0, (w - cw) // 2 + cw, h))
    else:
        ch = int(w / want)
        im = im.crop((0, (h - ch) // 2, w, (h - ch) // 2 + ch))
    im.resize(SIZE, Image.LANCZOS).save(dst, 'BMP')


def main():
    folders = sys.argv[1:]
    if not folders:
        print(__doc__)
        return 1
    os.makedirs(OUT, exist_ok=True)
    # The first folder first: a later one only for vehicles the earlier ones have no photo of.
    pools = [photos([f]) for f in folders]
    pool = [p for each in pools for p in each]
    used, lines, missing = set(), [], []
    for v in vehicles():
        p = next((hit for each in pools if (hit := pick(v, each))), None)
        if p is None:
            missing.append(f"{v['model']}  ({v['label'] or 'no name shown'})")
            continue
        save(p['path'], os.path.join(OUT, v['model'] + '.bmp'))
        used.add(p['path'])
        lines.append(f"{v['model']:<22} {v['label']:<28} <- {os.path.basename(p['path'])}")
    unused = [os.path.basename(p['path']) for p in pool if p['path'] not in used]
    with open(os.path.join(OUT, '_matches.txt'), 'w', encoding='utf-8') as f:
        f.write(f'{len(lines)} vehicles with a picture\n\n' + '\n'.join(lines))
        f.write(f'\n\n{len(missing)} vehicles without one\n\n' + '\n'.join(missing))
        f.write(f'\n\n{len(unused)} photos not used\n\n' + '\n'.join(unused) + '\n')
    print(f'{len(lines)} pictures written to {OUT}; {len(missing)} vehicles without one; {len(unused)} photos not used')
    return 0


if __name__ == '__main__':
    sys.exit(main())
