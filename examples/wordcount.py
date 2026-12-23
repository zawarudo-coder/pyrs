TEXT = """
the quick brown fox jumps over the lazy dog
the dog barks and the fox runs
quick quick slow slow slow
"""


def normalize(text):
    out = []
    word = ""
    for ch in text:
        if ch.isalpha():
            word += ch.lower()
        else:
            if word != "":
                out.append(word)
                word = ""
    if word != "":
        out.append(word)
    return out


words = normalize(TEXT)
counts = {}
for w in words:
    counts[w] = counts.get(w, 0) + 1

print("total words:", len(words))
print("unique:", len(counts))
for word, count in sorted(counts.items(), key=lambda kv: (-kv[1], kv[0]))[:5]:
    print("%-6s %d" % (word, count))

by_first = {}
for w in sorted(counts):
    first = w[0]
    if first not in by_first:
        by_first[first] = []
    by_first[first].append(w)
for letter in sorted(by_first):
    print(letter, by_first[letter])

lengths = set([len(w) for w in counts])
print(sorted(lengths))
longest = max(counts, key=lambda w: (len(w), w))
print("longest:", longest, len(longest))
short = min(words, key=len)
print("shortest:", short)
print("fox count:", counts["fox"], "cat count:", counts.get("cat", 0))
common = set(["the", "and", "fox"])
present = [w for w in sorted(counts) if w in common]
print("common present:", present)
