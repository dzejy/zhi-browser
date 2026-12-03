import React, { useState, useRef } from 'react';
import './newtab.css';
import './newtab.elegant.css';
import { DEFAULT_CATEGORIES, Category } from './defaultLinks';
import { Engine } from './defaultEngines';
import { SnowCanvas, SnowCanvasHandle } from './SnowCanvas';
import { SearchBar } from './SearchBar';
import { NavGrid } from './NavGrid';
import { SettingsDrawer } from './SettingsDrawer';
import { EditDialog } from './EditDialog';
import { normalizeCategories, normalizeEngines, readStoredJSON, readStoredValue } from './stored-data';

const STORAGE_KEY = 'zhi-nav-links';
const ENGINES_KEY = 'zhi-nav-engines';

interface NewTabPageProps {
  onNavigate: (url: string) => void;
}

export const NewTabPage: React.FC<NewTabPageProps> = ({ onNavigate }) => {
  const [categories, setCategories] = useState<Category[]>(() => normalizeCategories(readStoredJSON(STORAGE_KEY)));
  const [engines, setEngines] = useState<Engine[]>(() => normalizeEngines(readStoredJSON(ENGINES_KEY)));
  const [currentEngine, setCurrentEngine] = useState<Engine>(() => engines[0]);
  const [storageError, setStorageError] = useState('');
  const [isFocusMode, setIsFocusMode] = useState(false);
  const [isEditMode, setIsEditMode] = useState(false);
  const [snowMode, setSnowMode] = useState(() => readStoredValue('zhi-snow-mode') || 'extreme');
  const [snowPaused, setSnowPaused] = useState(() => readStoredValue('zhi-snow-paused') === 'true');
  const [isSettingsOpen, setIsSettingsOpen] = useState(false);
  
  const [dialogType, setDialogType] = useState<'none' | 'link' | 'category' | 'engines'>('none');
  const [editTarget, setEditTarget] = useState<{ catIdx: number; linkIdx: number | null } | null>(null);

  const snowRef = useRef<SnowCanvasHandle>(null);

  const saveStoredValue = (key: string, value: string): boolean => {
    try {
      localStorage.setItem(key, value);
      setStorageError('');
      return true;
    } catch {
      setStorageError('保存失败：本地存储不可用或空间不足。修改尚未保存，请重试。');
      return false;
    }
  };

  const saveCategories = (cats: Category[]): boolean => {
    if (!saveStoredValue(STORAGE_KEY, JSON.stringify(cats))) return false;
    setCategories(cats);
    return true;
  };

  const saveEngines = (engs: Engine[]): boolean => {
    const finalEngs = normalizeEngines(engs);
    if (!saveStoredValue(ENGINES_KEY, JSON.stringify(finalEngs))) return false;
    setEngines(finalEngs);
    setCurrentEngine(finalEngs.find((e: Engine) => e.name === currentEngine.name) || finalEngs[0]);
    return true;
  };

  const handleFocusToggle = (): void => {
    setIsFocusMode(!isFocusMode);
    if (snowRef.current) snowRef.current.triggerSnowBurst();
  };

  return (
    <div className={`newtab-page ${isFocusMode ? 'focus-mode' : ''} ${isEditMode ? 'edit-mode' : ''}`}>
      {storageError && <div className="newtab-storage-error" role="alert">{storageError}<button aria-label="关闭保存错误提示" onClick={() => setStorageError('')}>×</button></div>}
      <div className="bg-layer"></div>
      <div className="bg-overlay"></div>
      <SnowCanvas 
        ref={snowRef}
        snowAccumMode={snowMode}
        isFocusMode={isFocusMode}
        isPaused={snowPaused}
      />
      
      <div className="main-container">
        <button className="settings-btn" title="设置" onClick={() => setIsSettingsOpen(true)}>
          <svg viewBox="0 0 24 24"><path d="M19.14 12.94c.04-.3.06-.61.06-.94 0-.32-.02-.64-.07-.94l2.03-1.58a.49.49 0 00.12-.61l-1.92-3.32a.488.488 0 00-.59-.22l-2.39.96c-.5-.38-1.03-.7-1.62-.94l-.36-2.54a.484.484 0 00-.48-.41h-3.84c-.24 0-.43.17-.47.41l-.36 2.54c-.59.24-1.13.57-1.62.94l-2.39-.96a.49.49 0 00-.59.22L2.74 8.87c-.12.21-.08.47.12.61l2.03 1.58c-.05.3-.07.62-.07.94s.02.64.07.94l-2.03 1.58a.49.49 0 00-.12.61l1.92 3.32c.12.22.37.29.59.22l2.39-.96c.5.38 1.03.7 1.62.94l.36 2.54c.05.24.24.41.48.41h3.84c.24 0 .44-.17.47-.41l.36-2.54c.59-.24 1.13-.56 1.62-.94l2.39.96c.22.08.47 0 .59-.22l1.92-3.32c.12-.22.07-.47-.12-.61l-2.01-1.58zM12 15.6A3.6 3.6 0 1115.6 12 3.611 3.611 0 0112 15.6z"/></svg>
        </button>

        <SearchBar 
          currentEngine={currentEngine}
          engines={engines}
          onSearch={onNavigate}
          onChangeEngine={setCurrentEngine}
          onManageEngines={() => setDialogType('engines')}
          onFocusToggle={handleFocusToggle}
        />

        <NavGrid 
          categories={categories}
          isEditMode={isEditMode}
          onNavigate={onNavigate}
          onEditCategory={(ci) => {
            setEditTarget({ catIdx: ci, linkIdx: null });
            setDialogType('category');
          }}
          onEditLink={(ci, li) => {
            setEditTarget({ catIdx: ci, linkIdx: li });
            setDialogType('link');
          }}
        />
      </div>

      <div className="footer-left">Tips：雪太多的时候点击Z清理雪吧</div>
      <div className="footer-center">@Dzejy — 2026 — Zhi导航</div>
      <div className="footer-right">孤舟蓑笠翁，独钓寒江雪。</div>

      <SettingsDrawer 
        isOpen={isSettingsOpen}
        onClose={() => setIsSettingsOpen(false)}
        isEditMode={isEditMode}
        onEditModeChange={setIsEditMode}
        snowMode={snowMode}
        onSnowModeChange={(val) => {
          if (!saveStoredValue('zhi-snow-mode', val)) return;
          setSnowMode(val);
        }}
        snowPaused={snowPaused}
        onSnowPausedChange={(val) => {
          if (!saveStoredValue('zhi-snow-paused', String(val))) return;
          setSnowPaused(val);
        }}
        onResetAll={() => {
          if (confirm('确定恢复所有链接为默认值？自定义内容将丢失。')) {
            if (!saveCategories(structuredClone(DEFAULT_CATEGORIES))) return;
            setIsSettingsOpen(false);
          }
        }}
      />

      <EditDialog 
        type={dialogType}
        isOpen={dialogType !== 'none'}
        onClose={() => setDialogType('none')}
        initialName={
          dialogType === 'category' && editTarget 
            ? categories[editTarget.catIdx].name 
            : dialogType === 'link' && editTarget && editTarget.linkIdx !== null
            ? categories[editTarget.catIdx].links[editTarget.linkIdx].name
            : ''
        }
        initialUrl={
          dialogType === 'link' && editTarget && editTarget.linkIdx !== null
            ? categories[editTarget.catIdx].links[editTarget.linkIdx].url
            : ''
        }
        onSaveCategory={(name) => {
          if (name && editTarget) {
            const newCats = structuredClone(categories);
            newCats[editTarget.catIdx].name = name;
            if (!saveCategories(newCats)) return;
          }
          setDialogType('none');
        }}
        onSaveLink={(name, url) => {
          if (name && url && editTarget && editTarget.linkIdx !== null) {
            const newCats = structuredClone(categories);
            newCats[editTarget.catIdx].links[editTarget.linkIdx] = { name, url };
            if (!saveCategories(newCats)) return;
          }
          setDialogType('none');
        }}
        onResetLink={() => {
          if (editTarget) {
            const newCats = structuredClone(categories);
            const defaults = DEFAULT_CATEGORIES[editTarget.catIdx];
            if (!defaults) return;
            if (editTarget.linkIdx === null) {
              newCats[editTarget.catIdx].name = defaults.name;
            } else {
              const defaultLink = defaults.links[editTarget.linkIdx];
              if (!defaultLink) return;
              newCats[editTarget.catIdx].links[editTarget.linkIdx] = { ...defaultLink };
            }
            if (!saveCategories(newCats)) return;
          }
          setDialogType('none');
        }}
        engines={engines}
        onSaveEngines={(newEngs) => {
          if (!saveEngines(newEngs)) return;
          setDialogType('none');
        }}
      />
    </div>
  );
};
