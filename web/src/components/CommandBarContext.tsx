import { createContext, useContext } from "react";

export interface CommandBarOpenOptions {
  mode?: "search" | "operator";
  initialPrompt?: string;
}

export interface CommandBarContextValue {
  openCommandBar: (options?: CommandBarOpenOptions) => void;
}

const CommandBarContext = createContext<CommandBarContextValue | null>(null);

export const CommandBarProvider = CommandBarContext.Provider;

export function useCommandBar(): CommandBarContextValue | null {
  return useContext(CommandBarContext);
}
