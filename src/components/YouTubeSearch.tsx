import { ReactNode, useEffect, useState } from 'react';
import { Search, X } from 'lucide-react';
import { invoke } from '@tauri-apps/api/core';
import { VideoCard } from './VideoCard';
import { useYouTube } from '../hooks/useYouTube';
import { useDependencies } from '../contexts/DependencyContext';

interface YouTubeSearchProps {
  onSoundAdded?: () => void;
}

const Message = ({ title, children }: { title: string; children?: ReactNode }) => (
  <div className="py-16 text-center">
    <p className="text-sm text-gray-200">{title}</p>
    {children && <div className="mt-1 text-sm text-gray-400">{children}</div>}
  </div>
);

export const YouTubeSearch = ({ onSoundAdded }: YouTubeSearchProps) => {
  const [searchInput, setSearchInput] = useState('');
  const [showHelp, setShowHelp] = useState(false);
  const [updating, setUpdating] = useState(false);
  const [updateResult, setUpdateResult] = useState<{ ok: boolean; text: string } | null>(null);

  const {
    dependencies,
    isChecking,
    isDownloading,
    error: dependencyError,
    downloadDependencies,
    checkDependencies,
    checkDependenciesIfNeeded,
    areAllDependenciesAvailable,
    getMissingDependencies,
  } = useDependencies();

  const {
    searchResults,
    isSearching,
    searchQuery,
    nextPageToken,
    downloadingVideos,
    downloadProgress,
    downloadErrors,
    completedDownloads,
    error,
    searchVideos,
    loadMoreVideos,
    downloadVideo,
    clearError,
    clearSearch,
    resetDownloadState,
  } = useYouTube(onSoundAdded);

  useEffect(() => {
    checkDependenciesIfNeeded();
  }, [checkDependenciesIfNeeded]);

  const handleSearch = () => {
    if (searchInput.trim() && !isSearching) {
      searchVideos(searchInput);
    }
  };

  const handleClear = () => {
    setSearchInput('');
    clearSearch();
  };

  const handleUpdateYtDlp = async () => {
    setUpdating(true);
    setUpdateResult(null);
    try {
      await invoke('update_yt_dlp');
      setUpdateResult({ ok: true, text: 'yt-dlp is up to date. Try the download again.' });
    } catch (e) {
      setUpdateResult({ ok: false, text: String(e) });
    } finally {
      setUpdating(false);
    }
  };

  if (!dependencies) {
    return <Message title="Getting YouTube ready…" />;
  }

  if (!areAllDependenciesAvailable()) {
    return (
      <div className="panel max-w-2xl">
        <h2 className="text-base font-semibold">Set up YouTube downloads</h2>
        <p className="mt-1 text-sm text-gray-400">
          Midah needs {getMissingDependencies().join(' and ')} to download audio. They're saved in Midah's own folder.
        </p>
        <div className="mt-4 flex gap-2">
          <button onClick={downloadDependencies} disabled={isDownloading || isChecking} className="btn btn-light">
            {isDownloading ? 'Downloading…' : 'Download'}
          </button>
          <button onClick={checkDependencies} disabled={isDownloading || isChecking} className="btn">
            {isChecking ? 'Checking…' : 'Check again'}
          </button>
        </div>
        {dependencyError && <p role="alert" className="error-text mt-3">{dependencyError}</p>}
      </div>
    );
  }

  const hasResults = searchResults.length > 0;

  return (
    <div className="space-y-6">
      <div>
        <div className="flex items-center gap-2">
          <div className="relative w-full max-w-xl">
            <Search className="absolute left-3 top-1/2 h-4 w-4 -translate-y-1/2 text-gray-500 pointer-events-none" />
            <input
              type="text"
              aria-label="Search YouTube"
              aria-invalid={!!error}
              placeholder="Search YouTube or paste a link"
              value={searchInput}
              onChange={e => {
                setSearchInput(e.target.value);
                if (error) clearError();
              }}
              onKeyDown={e => e.key === 'Enter' && handleSearch()}
              className="field w-full pl-9 pr-9"
            />
            {searchInput && (
              <button
                type="button"
                onClick={handleClear}
                title="Clear"
                className="absolute right-3 top-1/2 -translate-y-1/2 text-gray-500 hover:text-gray-200"
              >
                <X className="h-4 w-4" />
              </button>
            )}
          </div>
          <button onClick={handleSearch} disabled={isSearching || !searchInput.trim()} className="btn btn-light h-10">
            {isSearching ? 'Searching…' : 'Search'}
          </button>
          <button onClick={() => setShowHelp(true)} className="ml-auto text-sm text-gray-400 hover:text-gray-200">
            Downloads not working?
          </button>
        </div>
        {error && <p role="alert" className="error-text mt-2">{error}</p>}
      </div>

      {hasResults && (
        <>
          <div className="grid grid-cols-2 lg:grid-cols-3 xl:grid-cols-4 gap-4">
            {searchResults.map(video => (
              <VideoCard
                key={video.id}
                video={video}
                onDownload={downloadVideo}
                isDownloading={downloadingVideos.has(video.id)}
                downloadProgress={downloadProgress.get(video.id) || 0}
                error={downloadErrors.get(video.id)}
                isCompleted={completedDownloads.has(video.id)}
                onResetDownload={resetDownloadState}
              />
            ))}
          </div>
          {nextPageToken && (
            <div className="text-center">
              <button onClick={() => loadMoreVideos()} disabled={isSearching} className="btn">
                {isSearching ? 'Loading…' : 'Load more'}
              </button>
            </div>
          )}
        </>
      )}

      {!hasResults && !error && (
        isSearching ? (
          <Message title="Searching…" />
        ) : searchQuery ? (
          <Message title={`No videos found for “${searchQuery}”`}>Check the spelling, or paste the video's link.</Message>
        ) : (
          <Message title="Find a video to add its audio to your sounds" />
        )
      )}

      {showHelp && (
        <div className="fixed inset-0 z-50 flex items-center justify-center p-4">
          <div className="absolute inset-0 bg-black/70" onClick={() => setShowHelp(false)} />
          <div role="dialog" aria-label="Downloads not working?" className="panel relative w-full max-w-md">
            <h2 className="text-base font-semibold">Downloads not working?</h2>
            <p className="mt-2 text-sm text-gray-300">
              YouTube changes often, and yt-dlp, the downloader Midah uses, has to catch up. Updating it fixes most failures.
            </p>
            <p className="mt-2 text-sm text-gray-400">
              Private, age-restricted and region-locked videos can't be downloaded.
            </p>
            {updateResult && (
              <p role="status" className={`mt-3 ${updateResult.ok ? 'text-sm text-gray-200' : 'error-text'}`}>{updateResult.text}</p>
            )}
            <div className="mt-5 flex justify-end gap-2">
              <button onClick={() => setShowHelp(false)} className="btn">Close</button>
              <button onClick={handleUpdateYtDlp} disabled={updating} className="btn btn-light">
                {updating ? 'Updating…' : 'Update yt-dlp'}
              </button>
            </div>
          </div>
        </div>
      )}
    </div>
  );
};
