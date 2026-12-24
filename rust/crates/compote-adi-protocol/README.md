# The protocol of compote-adi

compote starts `compote-adi`, a separate program under the GNU GPL version 2, to run Apple's ADI
code in Unicorn. The two talk over the program's standard input and output: no port, no file.
Nothing goes through its arguments or its environment, and it writes no log. This crate, under
the MIT licence, is the code both use; another program can speak the protocol from this page.

One process serves one identity. compote writes a request, reads its reply, and closes the
program's standard input when it is done. When the input closes for any reason, compote being
killed among them, the program ends at once, even in the middle of a request.

## Greeting

The program first writes one line of ASCII:

    compote-adi <protocol> <version>\n

This page describes protocol **1**. compote refuses another number, and says which program to
replace. The form of this line never changes; the number does with any other change.

## Messages

Numbers are little-endian. A message is

| Bytes | |
| --- | --- |
| 4 | the number of fields, 1 to 16 |
| 4 + n, for each field | its length, 64 MiB at most, and its bytes |

The first field is the name of the message, in ASCII. A *table* is UTF-8 text, a line for each
row, columns separated by one space, numbers in hexadecimal without a prefix. Only the last
column can hold spaces.

## Requests

Each has one reply: `ok` with the fields below, or `error`.

| Request | Fields | Fields of `ok` |
| --- | --- | --- |
| `mac` | the tables of the virtual Mac, below | |
| `image` | name; table of segments: address, size, offset in the data, length in the data; data | |
| `open` | identifier, 16 bytes; provisioning state, empty for a new identity | |
| `otp` | | machine ID; one-time password; provisioning state to keep |
| `start` | Apple's challenge (`spim`) | session, 4 bytes; answer to send Apple (`cpim`) |
| `end` | session, 4 bytes; Apple's `ptm`; Apple's `tk` | provisioning state to keep |

`mac` comes first, then an `image` for each of Apple's, then `open`, then the others.

The fields of `mac`:

1. table: name of a sysctl, its text
2. table: name of an entry point or of a value the program checks, its address or value
3. table: address, name of each function the program provides to Apple's code
4. table: address, name of each function of Apple's that Apple's code looks up by name
5. table: address of each stub of a shared-cache function, its target
6. table: address of each shared-cache pointer, its target
7. the bytes of Apple's `CoreFP.icxs`

compote downloads Apple's files, checks their SHA-256 and prepares the images: the program only
runs what it is given.

## Errors

`error` has two fields: the status Apple's code returned, 4 bytes, signed, or nothing when the
error isn't Apple's; and a message in UTF-8. Status -45061 is for an identity that isn't
provisioned. After an error the program goes on reading requests.
