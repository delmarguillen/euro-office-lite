# test_eo_inspect.py INSPECT: checks the WebSocket reading of the Inspector
# class of INSPECT (ci/eo-inspect.py) against a socket that hands out bytes
# in the reads it is given. No app and no network.
# Exit status: 0 every check passed, 1 otherwise.
import importlib.util
import json
import struct
import sys

HANDSHAKE = (
    b"HTTP/1.1 101 Switching Protocols\r\n"
    b"Upgrade: websocket\r\n"
    b"Connection: Upgrade\r\n\r\n"
)


def load_inspector(path):
    sys.dont_write_bytecode = True
    spec = importlib.util.spec_from_file_location('eo_inspect', path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


# A text frame as the server sends it: unmasked.
def text_frame(obj):
    data = json.dumps(obj).encode()
    if len(data) < 126:
        return bytes([0x81, len(data)]) + data
    return bytes([0x81, 126]) + struct.pack('>H', len(data)) + data


def target_created(target_id):
    return text_frame({
        'method': 'Target.targetCreated',
        'params': {'targetInfo': {'targetId': target_id, 'type': 'page'}},
    })


# Each recv returns the next of READS, cut to the size asked for; the rest of
# a read stays for the next recv, as a TCP socket does.
class FakeSocket:
    def __init__(self, reads):
        self.reads = list(reads)

    def sendall(self, data):
        pass

    def settimeout(self, seconds):
        pass

    def recv(self, size):
        if not self.reads:
            return b''
        chunk = self.reads.pop(0)
        if len(chunk) > size:
            self.reads.insert(0, chunk[size:])
        return chunk[:size]

    def close(self):
        pass


# The target the Inspector names after a handshake that arrives in READS.
def target_after(eo, reads):
    eo.socket.create_connection = lambda address, timeout: FakeSocket(reads)
    inspector = eo.Inspector('127.0.0.1', 3000, eo.DEFAULT_PATH, 1)
    try:
        return inspector.wait_target(tries=2)
    except RuntimeError as error:
        return 'error: %s' % error


def main(inspect_path):
    eo = load_inspector(inspect_path)
    frame = target_created('page-7')
    cases = [
        ('the first frame in the same read as the 101 answer',
         [HANDSHAKE + frame]),
        ('the first frame in a read of its own',
         [HANDSHAKE, frame]),
        ('the first frame cut between the 101 answer and the next read',
         [HANDSHAKE + frame[:3], frame[3:]]),
    ]
    failed = 0
    for name, reads in cases:
        got = target_after(eo, reads)
        if got == 'page-7':
            print('ok   %s' % name)
            continue
        failed += 1
        print('FAIL %s (%s)' % (name, got))
    return 1 if failed else 0


sys.exit(main(sys.argv[1]))
