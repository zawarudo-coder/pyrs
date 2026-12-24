# classes: attributes, methods, inheritance, dunder operators

class Vector:
    kind = "vec"

    def __init__(self, x, y):
        self.x = x
        self.y = y

    def __add__(self, other):
        return Vector(self.x + other.x, self.y + other.y)

    def __mul__(self, other):
        return Vector(self.x * other, self.y * other)

    def __eq__(self, other):
        return self.x == other.x and self.y == other.y

    def __repr__(self):
        return "Vector(%d, %d)" % (self.x, self.y)

    def norm2(self):
        return self.x * self.x + self.y * self.y


class Shape:
    def area(self):
        return 0

    def name(self):
        return "shape"

    def describe(self):
        return "%s area=%d" % (self.name(), self.area())


class Rect(Shape):
    def __init__(self, w, h):
        self.w = w
        self.h = h

    def area(self):
        return self.w * self.h

    def name(self):
        return "rect"


class Square(Rect):
    def __init__(self, side):
        self.w = side
        self.h = side

    def name(self):
        return "square"


v = Vector(1, 2)
w = Vector(3, 4)
print(repr(v + w), repr(v * 3), v == Vector(1, 2), v == w, (v + w).norm2())
print(v.kind, Vector.kind, type(v).__name__)

for s in [Rect(2, 3), Square(4)]:
    print(s.describe())

print(Rect(2, 3).area(), Square(5).area())
print([s.name() for s in [Shape(), Rect(1, 1), Square(2)]])
