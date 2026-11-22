import sys, os
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from disasm import Re

SKY = ("/mnt/c/Users/31899/work/downloadfiles/codex-26-1103-3517-0.msix/app/resources/"
       "cua_node/bin/node_modules/%40oai/sky/bin/windows/codex-computer-use.exe")

def sky():
    return Re(SKY)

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
