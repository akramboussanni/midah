import { Grid, List } from 'lucide-react';

export type ViewType = 'grid' | 'list';

interface ViewToggleProps {
  view: ViewType;
  onViewChange: (view: ViewType) => void;
  isLoading?: boolean;
}

export const ViewToggle = ({ view, onViewChange, isLoading = false }: ViewToggleProps) => {
  if (isLoading) {
    return (
      <div className="flex rounded-lg bg-control border border-line">
        <div className="p-2 rounded-l-lg bg-control animate-pulse">
          <div className="h-4 w-4 bg-control rounded"></div>
        </div>
        <div className="p-2 rounded-r-lg bg-control animate-pulse">
          <div className="h-4 w-4 bg-control rounded"></div>
        </div>
      </div>
    );
  }

  return (
    <div className="flex rounded-lg bg-control border border-line">
      <button
        onClick={() => onViewChange('grid')}
        className={`p-2 rounded-l-lg transition-colors duration-200 ${
          view === 'grid'
            ? 'bg-control text-fg'
            : 'text-dim hover:text-fg hover:bg-control-hover'
        }`}
        title="Grid view"
      >
        <Grid className="h-4 w-4" />
      </button>
      <button
        onClick={() => onViewChange('list')}
        className={`p-2 rounded-r-lg transition-colors duration-200 ${
          view === 'list'
            ? 'bg-control text-fg'
            : 'text-dim hover:text-fg hover:bg-control-hover'
        }`}
        title="List view"
      >
        <List className="h-4 w-4" />
      </button>
    </div>
  );
};
