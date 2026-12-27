import { Music, Download, Settings } from 'lucide-react';
import { TabType } from '../types';

interface NavigationProps {
  activeTab: TabType;
  onTabChange: (tab: TabType) => void;
}

export const Navigation = ({ activeTab, onTabChange }: NavigationProps) => {
  const tabs = [
    { id: 'sounds' as TabType, label: 'Sounds', icon: Music },
    { id: 'youtube' as TabType, label: 'YouTube', icon: Download },
    { id: 'settings' as TabType, label: 'Settings', icon: Settings }
  ];

  return (
    <nav aria-label="Main" className="flex h-full shrink-0 gap-1 lg:gap-3">
      {tabs.map(({ id, label, icon: Icon }) => (
        <button
          key={id}
          aria-current={activeTab === id ? 'page' : undefined}
          onClick={() => onTabChange(id)}
          className={`flex items-center gap-2 border-b-2 px-2 pt-0.5 text-sm font-medium -outline-offset-2 transition-colors ${
            activeTab === id
              ? 'border-fg text-fg'
              : 'border-transparent text-dim hover:border-line hover:text-fg'
          }`}
        >
          <Icon className="hidden h-4 w-4 lg:block" />
          {label}
        </button>
      ))}
    </nav>
  );
};
