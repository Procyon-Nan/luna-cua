/**
 * luna-cua 的 TypeScript 侧。
 *
 * 三个产物共用这一层：
 * - LivingFairy 插件用 `ComputerUseService` 驱动 helper
 * - ChatLuna 工具用 `createTools` 生成注册项
 * - 桌宠用 `onDispatch` 接收派发事件
 *
 * 这一层不含任何 UI 或 ChatLuna 依赖——协议、会话、工具定义都是纯 TypeScript。
 */

export * from './types.js'
export { Transport, type TransportOptions } from './transport.js'
export { Session, ActionFailure, ClickFailure, type SessionOptions } from './session.js'
export type { DesktopWindow, WindowView, ViewOptions, ViewClick, ViewScroll } from './window.js'
export { resolveHelperPath, findHelperPath } from './locate.js'
export {
  ComputerUseService,
  type ComputerUseActions,
  type ComputerUseServiceOptions,
} from './service.js'
export {
  createTools,
  type ContentBlock,
  type ToolContext,
  type ToolDefinition,
  type ToolResult,
  type ToolRisk,
} from './tools.js'
