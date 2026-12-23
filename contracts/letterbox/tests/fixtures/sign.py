"""Sign the letters the tests read, with dkimpy, a DKIM implementation apart from the contract's.

Run from this folder, with dkimpy (`pip install dkimpy`) and OpenSSL:

    python3 sign.py

It makes two throwaway RSA keys, of 2048 and 1024 bits, writes them to keys.txt, signs each
letter below with relaxed canonicalization, as large mail providers do, checks each signature
with dkimpy's own verifier, and writes the letters as .eml files. The keys sign nothing else.
"""

import base64
import re
import subprocess
import time

import dkim

# Every letter is signed at this time: 2027-01-15T08:00:00Z. The tests run their blocks near it.
SIGNED_AT = 1_800_000_000

KEYS = {
    "example.com": ("s2048", 2048),
    "example.org": ("s1024", 1024),
}

INBOX = "Letterbox <letters@letterbox.example>"


def base58(data):
    alphabet = b"123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz"
    n = int.from_bytes(data, "big")
    out = b""
    while n:
        n, r = divmod(n, 58)
        out = alphabet[r : r + 1] + out
    zeros = len(data) - len(data.lstrip(b"\0"))
    return (b"1" * zeros + out).decode()


# The address the withdrawal letter pays: 32 bytes of 0x11.
WALLET = base58(bytes([0x11] * 32))

LETTERS = {
    "send": (
        "example.com",
        b"From: Alice <alice@example.com>\r\n"
        b"To: " + INBOX.encode() + b"\r\n"
        b"Subject: send 25 to bob@example.org\r\n"
        b"Date: Fri, 15 Jan 2027 08:00:00 +0000\r\n"
        b"Message-ID: <send-1@mail.example.com>\r\n"
        b"MIME-Version: 1.0\r\n"
        b"Content-Type: text/plain\r\n"
        b"\r\n"
        b"Sent from my phone.\r\n",
    ),
    "withdraw": (
        "example.com",
        b"From: alice@example.com\r\n"
        b"To: letters@letterbox.example\r\n"
        b"Subject: withdraw 7 to " + WALLET.encode() + b"\r\n"
        b"Date: Fri, 15 Jan 2027 08:00:00 +0000\r\n"
        b"Message-ID: <withdraw-1@mail.example.com>\r\n"
        b"\r\n"
        b"\r\n",
    ),
    # White space, folds and capitals that relaxed canonicalization undoes.
    "folded": (
        "example.com",
        b"FROM:   \"Alice, of Example\"\r\n\t<alice@example.com>  \r\n"
        b"to: letters@letterbox.example\r\n"
        b"Subject:  Send\t 3\r\n   TO   carol@example.net \r\n"
        b"Message-Id: <folded-1@mail.example.com>\r\n"
        b"\r\n"
        b"Hello.\r\n",
    ),
    "small-key": (
        "example.org",
        b"From: Dave <dave@example.org>\r\n"
        b"To: " + INBOX.encode() + b"\r\n"
        b"Subject: send 1 to alice@example.com\r\n"
        b"Message-ID: <small-1@mail.example.org>\r\n"
        b"\r\n"
        b"\r\n",
    ),
}


def make_key(bits):
    pem = subprocess.run(
        ["openssl", "genrsa", str(bits)], check=True, capture_output=True
    ).stdout
    text = subprocess.run(
        ["openssl", "rsa", "-text", "-noout"], input=pem, check=True, capture_output=True
    ).stdout.decode()

    def number(name):
        block = re.search(name + r":\s*\n((?:\s+[0-9a-f:]+\n)+)", text).group(1)
        return int(re.sub(r"[\s:]", "", block), 16)

    der = subprocess.run(
        ["openssl", "rsa", "-pubout", "-outform", "DER"],
        input=pem,
        check=True,
        capture_output=True,
    ).stdout
    return pem, number("modulus"), number("privateExponent"), der


def main():
    keys = {domain: make_key(bits) for domain, (_, bits) in KEYS.items()}
    with open("keys.txt", "w") as out:
        out.write("# Throwaway test keys, made by sign.py. They sign nothing but these letters.\n")
        for domain, (selector, bits) in KEYS.items():
            _, n, d, _ = keys[domain]
            out.write(f"{domain} {selector} n {n:0{bits // 4}x}\n")
            out.write(f"{domain} {selector} d {d:0{bits // 4}x}\n")

    def dns(name, timeout=5):
        for domain, (selector, _) in KEYS.items():
            if name == f"{selector}._domainkey.{domain}.".encode():
                return b"v=DKIM1; k=rsa; p=" + base64.b64encode(keys[domain][3])
        return None

    dkim.time.time = lambda: SIGNED_AT
    for name, (domain, message) in LETTERS.items():
        selector = KEYS[domain][0]
        signature = dkim.sign(
            message,
            selector.encode(),
            domain.encode(),
            keys[domain][0],
            canonicalize=(b"relaxed", b"relaxed"),
        )
        letter = signature + message
        assert dkim.verify(letter, dnsfunc=dns), name
        with open(f"{name}.eml", "wb") as out:
            out.write(letter)


if __name__ == "__main__":
    main()
