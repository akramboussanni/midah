import { VideoInfo } from '../types';

interface VideoCardProps {
  video: VideoInfo;
  onDownload: (videoId: string, title: string) => Promise<void>;
  isDownloading: boolean;
  downloadProgress: number;
  error?: string;
  isCompleted: boolean;
  onResetDownload: (videoId: string) => void;
}

export const VideoCard = ({ 
  video, 
  onDownload, 
  isDownloading, 
  downloadProgress, 
  error,
  isCompleted,
  onResetDownload 
}: VideoCardProps) => {
  const formatDuration = (duration: string) => {
    if (duration.includes(':')) {
      return duration;
    }
    
    const match = duration.match(/PT(?:(\d+)H)?(?:(\d+)M)?(?:(\d+)S)?/);
    if (!match) return duration;
    
    const hours = parseInt(match[1] || '0');
    const minutes = parseInt(match[2] || '0');
    const seconds = parseInt(match[3] || '0');
    
    if (hours > 0) {
      return `${hours}:${minutes.toString().padStart(2, '0')}:${seconds.toString().padStart(2, '0')}`;
    }
    return `${minutes}:${seconds.toString().padStart(2, '0')}`;
  };

  const formatViewCount = (count: number) => {
    if (count >= 1000000) {
      return `${(count / 1000000).toFixed(1)}M`;
    } else if (count >= 1000) {
      return `${(count / 1000).toFixed(1)}K`;
    }
    return count.toString();
  };

  const plural = (n: number, unit: string) => `${n} ${unit}${n === 1 ? '' : 's'} ago`;

  const formatDate = (dateString: string) => {
    const date = new Date(dateString);
    const now = new Date();
    const diffInDays = Math.floor((now.getTime() - date.getTime()) / (1000 * 60 * 60 * 24));
    
    if (diffInDays === 0) return 'Today';
    if (diffInDays === 1) return 'Yesterday';
    if (diffInDays < 7) return `${diffInDays} days ago`;
    if (diffInDays < 30) return plural(Math.floor(diffInDays / 7), 'week');
    if (diffInDays < 365) return plural(Math.floor(diffInDays / 30), 'month');
    return plural(Math.floor(diffInDays / 365), 'year');
  };

  const handleDownload = async () => {
    if (isCompleted) {
      onResetDownload(video.id);
    } else {
      await onDownload(video.id, video.title);
    }
  };

  const label = isCompleted
    ? 'Added to sounds'
    : isDownloading
    ? `Downloading ${Math.round(downloadProgress)}%`
    : error
    ? 'Try again'
    : 'Download';

  // A pasted link has no view count, duration or real publish date.
  const details = video.view_count
    ? `${formatViewCount(video.view_count)} views · ${formatDate(video.published_at)}`
    : null;

  return (
    <div className="flex flex-col overflow-hidden rounded-lg border border-gray-800 bg-gray-900/60">
      <div className="relative aspect-video bg-gray-800">
        <img src={video.thumbnail} alt="" className="h-full w-full object-cover" />
        {video.duration && (
          <span className="absolute bottom-2 right-2 rounded bg-black/80 px-1.5 py-0.5 text-xs text-white">
            {formatDuration(video.duration)}
          </span>
        )}
      </div>
      <div className="flex flex-1 flex-col p-3">
        <h3 className="text-sm font-medium text-white line-clamp-2" title={video.title}>{video.title}</h3>
        <p className="mt-1 truncate text-xs text-gray-400">{video.channel_title}</p>
        {details && <p className="text-xs text-gray-400">{details}</p>}
        <div className="mt-auto pt-3">
          {error && <p role="alert" className="error-text mb-2 break-words">{error}</p>}
          <button onClick={handleDownload} disabled={isDownloading} className="btn w-full">{label}</button>
          {isDownloading && (
            <div className="mt-2 h-1 overflow-hidden rounded bg-gray-700">
              <div className="h-full bg-white transition-all" style={{ width: `${downloadProgress}%` }} />
            </div>
          )}
        </div>
      </div>
    </div>
  );
};
