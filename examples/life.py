WIDTH = 10
HEIGHT = 8


def neighbor_count(cells, x, y):
    n = 0
    for dx in (-1, 0, 1):
        for dy in (-1, 0, 1):
            if dx == 0 and dy == 0:
                continue
            if (x + dx, y + dy) in cells:
                n += 1
    return n


def step(cells):
    candidates = set()
    for (x, y) in cells:
        for dx in (-1, 0, 1):
            for dy in (-1, 0, 1):
                candidates.add((x + dx, y + dy))
    nxt = set()
    for (x, y) in candidates:
        n = neighbor_count(cells, x, y)
        if (x, y) in cells:
            if n == 2 or n == 3:
                nxt.add((x, y))
        else:
            if n == 3:
                nxt.add((x, y))
    return nxt


def show(cells):
    lines = []
    for y in range(HEIGHT):
        row = ""
        for x in range(WIDTH):
            if (x, y) in cells:
                row += "#"
            else:
                row += "."
        lines.append(row)
    print("\n".join(lines))
    print()


glider = [(1, 0), (2, 1), (0, 2), (1, 2), (2, 2)]
cells = set(glider)
for gen in range(4):
    print("gen", gen, "population", len(cells))
    show(cells)
    cells = step(cells)
print("final sorted:", sorted(cells))
