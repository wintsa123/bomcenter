import { createContext, useContext } from 'react';

export interface ImportContextValue {
  openImport: (defaultProjectId?: number) => void;
}

export const ImportContext = createContext<ImportContextValue>({
  openImport: () => undefined,
});

export function useImportOpener(): ImportContextValue {
  return useContext(ImportContext);
}
