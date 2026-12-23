class Node:
    def __init__(self, value, nxt=None):
        self.value = value
        self.next = nxt


class LinkedList:
    def __init__(self, items=None):
        self.head = None
        self._size = 0
        if items is not None:
            for item in items:
                self.append(item)

    def append(self, value):
        node = Node(value)
        if self.head is None:
            self.head = node
        else:
            cur = self.head
            while cur.next is not None:
                cur = cur.next
            cur.next = node
        self._size += 1
        return self

    def prepend(self, value):
        self.head = Node(value, self.head)
        self._size += 1
        return self

    def pop(self):
        if self.head is None:
            raise IndexError("pop from empty list")
        value = self.head.value
        self.head = self.head.next
        self._size -= 1
        return value

    def __len__(self):
        return self._size

    def __iter__(self):
        self._cur = self.head
        return self

    def __next__(self):
        if self._cur is None:
            raise StopIteration
        value = self._cur.value
        self._cur = self._cur.next
        return value

    def __getitem__(self, index):
        if index < 0:
            index += self._size
        if index < 0 or index >= self._size:
            raise IndexError("list index out of range")
        cur = self.head
        for _ in range(index):
            cur = cur.next
        return cur.value

    def __contains__(self, value):
        for item in self:
            if item == value:
                return True
        return False

    def __repr__(self):
        return "LinkedList(" + repr(list(self)) + ")"

    def reverse(self):
        prev = None
        cur = self.head
        while cur is not None:
            nxt = cur.next
            cur.next = prev
            prev = cur
            cur = nxt
        self.head = prev
        return self


nums = LinkedList([1, 2, 3])
nums.append(4).append(5)
nums.prepend(0)
print(nums, len(nums), nums[0], nums[-1], 3 in nums, 9 in nums)
print(nums.pop(), len(nums))
print(list(nums), sum(nums), sorted(nums))
nums.reverse()
print(nums, list(nums))
for x in nums:
    if x == 3:
        print("found 3")
        break
try:
    nums[99]
except IndexError as e:
    print("index error:", str(e))
for _ in range(5):
    nums.pop()
try:
    nums.pop()
except IndexError as e:
    print("empty:", str(e))
