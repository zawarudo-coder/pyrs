class BankError(Exception):
    pass


class InsufficientFunds(BankError):
    pass


class AccountNotFound(BankError):
    pass


class Account:
    counter = 0

    def __init__(self, owner, balance=0):
        Account.counter += 1
        self.id = Account.counter
        self.owner = owner
        self.balance = balance
        self.history = []

    def deposit(self, amount):
        if amount <= 0:
            raise ValueError("deposit must be positive")
        self.balance += amount
        self.history.append(("deposit", amount))

    def withdraw(self, amount):
        if amount > self.balance:
            raise InsufficientFunds("%s has only %d" % (self.owner, self.balance))
        self.balance -= amount
        self.history.append(("withdraw", amount))

    def __str__(self):
        return "Account(%d, %s, %d)" % (self.id, self.owner, self.balance)


class Bank:
    def __init__(self):
        self.accounts = {}

    def open(self, owner, balance=0):
        acc = Account(owner, balance)
        self.accounts[acc.id] = acc
        return acc

    def get(self, account_id):
        if account_id not in self.accounts:
            raise AccountNotFound("no account %d" % account_id)
        return self.accounts[account_id]

    def transfer(self, src_id, dst_id, amount):
        src = self.get(src_id)
        dst = self.get(dst_id)
        src.withdraw(amount)
        dst.deposit(amount)

    def total(self):
        return sum([a.balance for a in self.accounts.values()])


bank = Bank()
alice = bank.open("alice", 100)
bob = bank.open("bob")
print(alice, bob, bank.total())

alice.deposit(50)
bank.transfer(alice.id, bob.id, 30)
print(alice, bob, bank.total())

for action in ["withdraw", "missing"]:
    try:
        if action == "withdraw":
            bob.withdraw(1000)
        else:
            bank.get(999)
    except InsufficientFunds as e:
        print("insufficient:", str(e))
    except BankError as e:
        print("bank error:", str(e))
    except Exception as e:
        print("other:", type(e).__name__, str(e))

try:
    bob.deposit(-5)
except ValueError as e:
    print("value:", str(e))

try:
    bank.transfer(alice.id, 999, 10)
except AccountNotFound as e:
    print("not found:", str(e))

print(alice.history, bob.history)
print(bank.total(), len(bank.accounts))
