import sys, os
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from disasm import Re

def sky(path):
    """读取调用方指定的 Windows 参考二进制文件。"""
    return Re(path)

def dump(r, start, end, mark=None, limit=None):
    for i, ins in enumerate(r.disas(start, end)):
        if limit is not None and i >= limit: break
        tgt = r.rip_target(ins); ann = ''
        if tgt:
            s = r.string_at_len(tgt, 30)
            if s and all(32 <= ord(c) < 127 for c in s) and len(s) > 2:
                ann = f'  ; {s!r}'
        c = r.call_target(ins)
        if isinstance(c, tuple): ann += f'  ; => {c[1]}'
        m = ' <<<' if mark and ins.address == mark else ''
        print(f'{ins.address:06x} {ins.mnemonic:<7} {ins.op_str}{ann}{m}')
