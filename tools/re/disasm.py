"""反汇编辅助：按函数边界反汇编，解 RIP 相对引用，解码长度前缀字符串。"""
import struct, sys
sys.path.insert(0, __file__.rsplit('/',1)[0])
from pe import PE
import capstone

class Re:
    def __init__(self, path):
        self.pe = PE(path)
        self.md = capstone.Cs(capstone.CS_ARCH_X86, capstone.CS_MODE_64)
        self.md.detail = True
        text = next(s for s in self.pe.sections if s["name"] == ".text")
        self.text_off = text["raddr"]
        self.text_rva = text["vaddr"]
        self.text_size = text["vsize"]
        self.text = self.pe.data[self.text_off:self.text_off + self.text_size]
        self.funcs = self.pe.functions()
        self.thunks = self._find_thunks()
        self.iat = {rva: (dll, name) for rva, dll, name in self.pe.imports()}

    def _find_thunks(self):
        """扫描 FF 25 disp32 → 导入跳板。"""
        out = {}
        i = 0
        while i < len(self.text) - 6:
            if self.text[i] == 0xFF and self.text[i+1] == 0x25:
                disp = struct.unpack_from("<i", self.text, i+2)[0]
                target = self.text_rva + i + 6 + disp
                out[self.text_rva + i] = target
                i += 6
                continue
            i += 1
        return out

    def func_at(self, rva):
        for b, e, u in self.funcs:
            if b <= rva < e:
                return (b, e)
        return None

    def disas(self, rva, end=None):
        off = self.pe.rva_to_off(rva)
        if off is None: return []
        if end is None:
            f = self.func_at(rva)
            end = f[1] if f else rva + 200
        n = end - rva
        code = self.pe.data[off:off+n]
        return list(self.md.disasm(code, rva))

    def string_at_len(self, rva, length=None):
        """长度前缀字符串：首字节是长度（<0x80 时）。"""
        b = self.pe.read(rva, 1)
        if not b: return None
        if length is None:
            if b[0] < 0x80:
                length = b[0]
                start = 1
            else:
                return None
        else:
            start = 0
        raw = self.pe.read(rva + start, length)
        return raw.decode("utf-8", "replace") if raw else None

    def rip_target(self, ins):
        """lea/mov 的 RIP 相对目标 RVA。"""
        if "rip" not in ins.op_str: return None
        for op in ins.operands:
            if op.type == capstone.x86.X86_OP_MEM and op.mem.base == capstone.x86.X86_REG_RIP:
                return ins.address + ins.size + op.mem.disp
        return None

    def call_target(self, ins):
        """call/jmp 的目标。导入调用返回 (dll, name)。"""
        if ins.mnemonic not in ("call", "jmp"): return None
        for op in ins.operands:
            if op.type == capstone.x86.X86_OP_IMM:
                t = op.imm
                if t in self.thunks:
                    iat = self.thunks[t]
                    return self.iat.get(iat, ("?", "?"))
                return t
        return None
