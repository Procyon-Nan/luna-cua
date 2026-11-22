/**
 * ChatLuna 适配层：把 luna-cua 的工具定义翻译成 `@chatluna/tool` 的
 * `ToolDefinition`。
 *
 * 分层的理由：协议层与工具逻辑不认识 ChatLuna。ChatLuna 的工具契约是
 * `defineTool` + schemastery `Schema` + `run`/`render`，与这里自己的
 * `ToolDefinition`（JSON Schema + `handler`）形状不同。这一层只做形状翻译，
 * 不做业务判断——判断已经在 `tools.ts` 里了。
 *
 * 这一层是**可选的**：`@chatluna/tool` 与 `@chatluna/schema` 是 peer
 * 依赖，只用协议层的宿主直接 `import '@lunacua/core'` 即可，不会加载这个模块。
 */

import { Schema } from '@chatluna/schema'
import {
  defineTool,
  type ToolCallContext,
  type ToolDefinition as ChatlunaTool,
} from '@chatluna/tool'

import type {
  ContentBlock,
  ToolContext,
  ToolDefinition as LunaTool,
  ToolResult,
} from '../tools.js'

/** luna-cua 工具结果里可能是图片的那一段。 */
type ChatlunaBlock =
  | { type: 'text'; text: string }
  | { type: 'file'; mediaType: string; data: { type: 'data'; data: string } }

/** 把 luna-cua 的 `ToolResult` 摊成 ChatLuna 的普通返回值。 */
function toValue(result: ToolResult): unknown {
  if (result.type === 'text') return { text: result.text }
  return { content: result.content.map(toBlock) }
}

function toBlock(block: ContentBlock): ChatlunaBlock {
  if (block.type === 'text') return { type: 'text', text: block.text }
  return { type: 'file', mediaType: block.mediaType, data: block.data }
}

/**
 * JSON Schema 节点 → schemastery 节点。
 *
 * 只覆盖 luna-cua 实际用到的关键字：`type` / `enum` / `description` /
 * `minimum` / `maximum` / `default` / `items` / `properties` / `required`。
 * 遇到别的一律报错——静默忽略会让参数形状与描述不一致，而模型是按描述填
 * 参数的。
 */
function toSchema(node: Record<string, unknown>, path: string): Schema {
  let out: Schema
  if (Array.isArray(node.enum)) {
    out = Schema.union([...(node.enum as string[])]) as Schema
  } else {
    switch (node.type) {
      case 'string':
        out = Schema.string()
        break
      case 'number':
        out = Schema.number()
        break
      case 'integer':
        out = Schema.natural()
        break
      case 'boolean':
        out = Schema.boolean()
        break
      case 'array': {
        if (!isRecord(node.items)) {
          throw new Error(`at ${path}: array without an object "items"`)
        }
        out = Schema.array(toSchema(node.items, `${path}[]`)) as Schema
        break
      }
      case 'object': {
        if (!isRecord(node.properties)) {
          // 自由形态的对象（`computer_policy` 的 `policy`）不做结构校验。
          out = Schema.dict(Schema.any()) as Schema
          break
        }
        const keys = new Set(Array.isArray(node.required) ? (node.required as string[]) : [])
        const shape: Record<string, Schema> = {}
        for (const [key, child] of Object.entries(node.properties)) {
          if (!isRecord(child)) throw new Error(`at ${path}.${key}: not a schema object`)
          const field = toSchema(child, `${path}.${key}`)
          // `Schema.args` 会把没有 optional 的字段判为必填。
          shape[key] = keys.has(key) ? field : field.optional()
        }
        out = Schema.object(shape) as Schema
        break
      }
      default:
        throw new Error(`at ${path}: unsupported type ${JSON.stringify(node.type)}`)
    }
  }
  if (typeof node.description === 'string') out = out.description(node.description)
  if (typeof node.minimum === 'number') out = out.min(node.minimum)
  if (typeof node.maximum === 'number') out = out.max(node.maximum)
  if (node.default !== undefined) out = out.default(node.default)
  return out
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value)
}

/**
 * 一个 luna-cua 工具 → 一个 ChatLuna 工具。
 *
 * `run` 返回普通对象；带图片的结果由 `render.result` 转成文件块，与
 * `@chatluna/tool-fs` 的做法一致。模型因此能直接看到截图，而不是拿到一段
 * base64 文本。
 */
export function toChatlunaTool(tool: LunaTool, context: ToolContext): ChatlunaTool {
  const args = toArgsSchema(tool.parameters as Record<string, unknown>, tool.name)
  const permission = tool.permission

  return defineTool({
    name: tool.name,
    description: tool.description,
    args,
    traits: {
      effect: tool.traits?.effect as 'read' | 'write' | 'exec' | undefined,
      parallel: tool.traits?.parallel as boolean | undefined,
      timeout: tool.traits?.timeout as number | undefined,
    },
    // 权限名与 ChatLuna 的默认名一致（`tool:<name>`），等级由 `effect` 推出。
    // 这里补上它推不出的部分：`dangerous` 会把默认放行改成先询问。
    permission: permission ? () => ({ name: permission.name, risk: permission.risk }) : undefined,
    async run(input: Record<string, unknown>, call: ToolCallContext) {
      return toValue(await tool.handler(input, { ...context, turnId: context.turnId }))
    },
    render: {
      result: (_input: Record<string, unknown>, value) => {
        if (!isRecord(value) || !Array.isArray(value.content)) return undefined
        const blocks = value.content as ChatlunaBlock[]
        if (!blocks.some((block) => block.type === 'file')) return undefined
        return { kind: 'generic', content: blocks }
      },
    },
  }) as unknown as ChatlunaTool
}

/** 工具顶层参数一律是一个对象；`Schema.args` 要求展开这个对象的字段。 */
function toArgsSchema(parameters: Record<string, unknown>, name: string): Schema<any, any> {
  if (parameters.type !== 'object' || !isRecord(parameters.properties)) {
    throw new Error(`${name}: tool parameters must be an object schema`)
  }
  const required = new Set(Array.isArray(parameters.required) ? (parameters.required as string[]) : [])
  const shape: Record<string, Schema> = {}
  for (const [key, child] of Object.entries(parameters.properties)) {
    if (!isRecord(child)) throw new Error(`${name}.${key}: not a schema object`)
    const field = toSchema(child, `${name}.${key}`)
    shape[key] = required.has(key) ? field : field.optional()
  }
  return Schema.args(shape) as unknown as Schema<any, any>
}

/**
 * 生成全部 ChatLuna 工具，顺序与 `createTools` 相同。
 */
export function createChatlunaTools(tools: LunaTool[], context: ToolContext): ChatlunaTool[] {
  return tools.map((tool) => toChatlunaTool(tool, context))
}