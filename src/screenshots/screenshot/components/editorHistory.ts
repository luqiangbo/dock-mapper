export interface EditorHistoryState {
  canUndo: boolean;
  canRedo: boolean;
}
export const EMPTY_EDITOR_HISTORY: EditorHistoryState = { canUndo: false, canRedo: false };
