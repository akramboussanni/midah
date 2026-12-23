import { useState, useCallback, useEffect } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { VideoInfo, SearchResult } from '../types';

// Errors from Tauri commands are plain strings.
const errorMessage = (err: unknown, fallback: string): string =>
  typeof err === 'string' && err ? err : err instanceof Error ? err.message : fallback;

const searchError = (err: unknown): string => {
  const text = errorMessage(err, '');
  if (/not found|not embeddable|video ID/i.test(text)) return "That video isn't available. Check the link.";
  return "Couldn't reach YouTube. Check your connection and try again.";
};

const downloadError = (err: unknown): string => {
  const text = errorMessage(err, '');
  if (/private/i.test(text)) return 'This video is private.';
  if (/confirm your age|age-restricted/i.test(text)) return 'This video is age-restricted.';
  if (/not available in your country|not made this video available/i.test(text)) return "This video isn't available in your country.";
  if (/video unavailable|has been removed/i.test(text)) return 'This video is no longer available.';
  if (/403|forbidden/i.test(text)) return 'YouTube blocked the download. Try again in a few minutes.';
  if (/resolve|timed out|network|connection/i.test(text)) return 'The connection dropped. Try again.';
  return `Couldn't download this video${text ? `: ${text}` : '.'}`;
};

const isYouTubeUrl = (input: string): boolean => {
  return input.includes('youtube.com') || input.includes('youtu.be');
};

export const useYouTube = (onSoundAdded?: () => void) => {
  const [searchResults, setSearchResults] = useState<VideoInfo[]>([]);
  const [isSearching, setIsSearching] = useState(false);
  const [searchQuery, setSearchQuery] = useState('');
  const [nextPageToken, setNextPageToken] = useState<string | undefined>();
  const [downloadingVideos, setDownloadingVideos] = useState<Set<string>>(new Set());
  const [downloadProgress, setDownloadProgress] = useState<Map<string, number>>(new Map());
  const [downloadStatus, setDownloadStatus] = useState<Map<string, string>>(new Map());
  const [completedDownloads, setCompletedDownloads] = useState<Set<string>>(new Set());
  const [downloadErrors, setDownloadErrors] = useState<Map<string, string>>(new Map());
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    const unlisten = listen('youtube-download-progress', (event) => {
      const { video_id, progress, status } = event.payload as { 
        video_id: string; 
        progress: number; 
        status: string;
      };
      
      setDownloadProgress(prev => new Map(prev).set(video_id, progress));
      setDownloadStatus(prev => new Map(prev).set(video_id, status));
      
      if (status === 'completed') {
        setCompletedDownloads(prev => new Set(prev).add(video_id));
        setDownloadingVideos(prev => {
          const newSet = new Set(prev);
          newSet.delete(video_id);
          return newSet;
        });
      }
      
      if (status === 'error') {
        setDownloadingVideos(prev => {
          const newSet = new Set(prev);
          newSet.delete(video_id);
          return newSet;
        });
      }
    });

    return () => {
      unlisten.then(fn => fn());
    };
  }, []);

  const searchVideos = useCallback(async (query: string, maxResults: number = 20) => {
    if (!query.trim()) {
      setSearchResults([]);
      setNextPageToken(undefined);
      return;
    }

    setIsSearching(true);
    setError(null);

    try {
      if (isYouTubeUrl(query)) {
        const videoInfo: VideoInfo = await invoke('get_video_info_by_url', { url: query });
        setSearchResults([videoInfo]);
        setNextPageToken(undefined);
        setSearchQuery(query);
      } else {
        const result: SearchResult = await invoke('search_videos', {
          query,
          maxResults,
          pageToken: undefined,
        });

        setSearchResults(result.videos);
        setNextPageToken(result.next_page_token);
        setSearchQuery(query);
      }
    } catch (err) {
      setError(searchError(err));
      console.error('YouTube search error:', err);
    } finally {
      setIsSearching(false);
    }
  }, []);

  const loadMoreVideos = useCallback(async (maxResults: number = 20) => {
    if (!nextPageToken || !searchQuery) return;

    setIsSearching(true);
    setError(null);

    try {
      const result: SearchResult = await invoke('search_videos', {
        query: searchQuery,
        maxResults,
        pageToken: nextPageToken,
      });

      setSearchResults(prev => [...prev, ...result.videos]);
      setNextPageToken(result.next_page_token);
    } catch (err) {
      setError(searchError(err));
      console.error('YouTube load more error:', err);
    } finally {
      setIsSearching(false);
    }
  }, [nextPageToken, searchQuery]);

  const getVideoInfo = useCallback(async (videoId: string): Promise<VideoInfo | null> => {
    try {
      const videoInfo: VideoInfo = await invoke('get_video_info', { videoId });
      return videoInfo;
    } catch (err) {
      console.error('Failed to get video info:', err);
      return null;
    }
  }, []);

  const downloadVideo = useCallback(async (videoId: string, videoTitle: string) => {
    if (downloadingVideos.has(videoId)) {
      return;
    }

    setCompletedDownloads(prev => {
      const newSet = new Set(prev);
      newSet.delete(videoId);
      return newSet;
    });

    setDownloadingVideos(prev => new Set(prev).add(videoId));
    setDownloadProgress(prev => new Map(prev).set(videoId, 0));
    setDownloadStatus(prev => new Map(prev).set(videoId, 'starting'));
    setDownloadErrors(prev => {
      const newMap = new Map(prev);
      newMap.delete(videoId);
      return newMap;
    });

    try {
      const appDataDir = await invoke('get_app_data_dir');
      const downloadsDir = `${appDataDir}/downloads`;
      
      await invoke('create_directory', { path: downloadsDir });

      const outputPath = `${downloadsDir}/${videoId}.mp3`;
      
      const result: string = await invoke('download_video', {
        videoId,
        outputPath,
      });

      await invoke('add_sound', {
        request: {
          name: videoTitle,
          file_path: result,
          category: 'YouTube',
          volume: 1.0,
        },
      });

      if (onSoundAdded) {
        onSoundAdded();
      }

      console.log('Video downloaded successfully:', result);
    } catch (err) {
      setDownloadErrors(prev => new Map(prev).set(videoId, downloadError(err)));
      console.error('Download error:', err);
      
      setDownloadingVideos(prev => {
        const newSet = new Set(prev);
        newSet.delete(videoId);
        return newSet;
      });
      setDownloadProgress(prev => {
        const newMap = new Map(prev);
        newMap.delete(videoId);
        return newMap;
      });
      setDownloadStatus(prev => {
        const newMap = new Map(prev);
        newMap.delete(videoId);
        return newMap;
      });
    }
  }, [downloadingVideos, onSoundAdded]);

  const clearError = useCallback(() => {
    setError(null);
  }, []);

  const clearSearch = useCallback(() => {
    setSearchResults([]);
    setSearchQuery('');
    setNextPageToken(undefined);
    setError(null);
  }, []);

  const resetDownloadState = useCallback((videoId: string) => {
    setCompletedDownloads(prev => {
      const newSet = new Set(prev);
      newSet.delete(videoId);
      return newSet;
    });
    setDownloadProgress(prev => {
      const newMap = new Map(prev);
      newMap.delete(videoId);
      return newMap;
    });
    setDownloadStatus(prev => {
      const newMap = new Map(prev);
      newMap.delete(videoId);
      return newMap;
    });
  }, []);

  return {
    searchResults,
    isSearching,
    searchQuery,
    nextPageToken,
    downloadingVideos,
    downloadProgress,
    downloadStatus,
    downloadErrors,
    completedDownloads,
    error,
    searchVideos,
    loadMoreVideos,
    getVideoInfo,
    downloadVideo,
    clearError,
    clearSearch,
    resetDownloadState,
  };
}; 