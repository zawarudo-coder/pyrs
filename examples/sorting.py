def quicksort(xs):
    if len(xs) <= 1:
        return list(xs)
    pivot = xs[len(xs) // 2]
    small = [x for x in xs if x < pivot]
    equal = [x for x in xs if x == pivot]
    large = [x for x in xs if x > pivot]
    return quicksort(small) + equal + quicksort(large)


def merge(a, b):
    out = []
    i = 0
    j = 0
    while i < len(a) and j < len(b):
        if a[i] <= b[j]:
            out.append(a[i])
            i += 1
        else:
            out.append(b[j])
            j += 1
    out.extend(a[i:])
    out.extend(b[j:])
    return out


def mergesort(xs):
    if len(xs) <= 1:
        return list(xs)
    mid = len(xs) // 2
    return merge(mergesort(xs[:mid]), mergesort(xs[mid:]))


def insertion_sort(xs):
    out = list(xs)
    for i in range(1, len(out)):
        key = out[i]
        j = i - 1
        while j >= 0 and out[j] > key:
            out[j + 1] = out[j]
            j -= 1
        out[j + 1] = key
    return out


data = [37, 12, 91, 5, 64, 23, 78, 3, 42, 17, 88, 55, 1, 96, 30]
print(quicksort(data))
print(mergesort(data))
print(insertion_sort(data))
print(sorted(data))
pairs = [(3, "c"), (1, "a"), (2, "b"), (1, "z")]
print(sorted(pairs))
print(sorted(pairs, key=lambda p: p[1], reverse=True))
words = ["pear", "fig", "apple", "kiwi", "banana"]
print(sorted(words, key=len))
print([1, 2, 3] == sorted(data)[-3:], len(data))
