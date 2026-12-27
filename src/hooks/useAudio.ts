import { useState, useEffect } from 'react';
import { listen } from '@tauri-apps/api/event';
import { invoke } from '@tauri-apps/api/core';
import { AudioDevice, MicStatus } from '../types';

export const useAudio = () => {
  const [audioDevices, setAudioDevices] = useState<AudioDevice[]>([]);
  const [selectedOutputDevice, setSelectedOutputDevice] = useState<string>('');
  const [selectedInputDevice, setSelectedInputDevice] = useState<string>('');
  const [virtualVolume, setVirtualVolume] = useState(1.0);
  const [outputVolume, setOutputVolume] = useState(1.0);
  const [micStatus, setMicStatus] = useState<MicStatus | null>(null);
  const [micBusy, setMicBusy] = useState(false);
  const [micError, setMicError] = useState<string | null>(null);
  const [playingSounds, setPlayingSounds] = useState<Set<string>>(new Set());
  const [pausedSounds, setPausedSounds] = useState(new Map<string, number>());
  const forgetPause = (id: string) => setPausedSounds(prev => {
    if (!prev.has(id)) return prev;
    const next = new Map(prev);
    next.delete(id);
    return next;
  });
  const setSoundPaused = (id: string, paused: boolean) =>
    invoke('set_sound_paused', { id, paused }).catch(console.error);

  const [localOnlySounds, setLocalOnlySounds] = useState<Set<string>>(new Set());

  useEffect(() => {
    const unlisten = listen<[string, boolean, boolean, number | null]>('playback-change', ({ payload }) => {
      const [id, active, local, position] = payload;
      if (position == null) forgetPause(id);
      else setPausedSounds(prev => new Map(prev).set(id, position));
      const update = (previous: Set<string>, include: boolean) => {
        const next = new Set(previous);
        if (include) next.add(id);
        else next.delete(id);
        return next;
      };
      setPlayingSounds(prev => update(prev, active));
      setLocalOnlySounds(prev => update(prev, local));
    });
    const reset = listen('playback-reset', () => {
      setPlayingSounds(new Set());
      setPausedSounds(new Map());
      setLocalOnlySounds(new Set());
    });
    return () => {
      unlisten.then(remove => remove());
      reset.then(remove => remove());
    };
  }, []);

  const loadAudioDevices = async () => {
    try {
      const devices = await invoke<AudioDevice[]>('get_audio_devices');
      
            setAudioDevices(devices);
      
      const defaultOutputDevice = devices.find(d => d.device_type === 'output' && d.is_default);
      if (defaultOutputDevice) {
        setSelectedOutputDevice(defaultOutputDevice.name);
      }

      const defaultInputDevice = devices.find(d => d.device_type === 'input' && d.is_default);
      if (defaultInputDevice) {
        setSelectedInputDevice(defaultInputDevice.name);
      }
    } catch (error) {
      console.error('Failed to load audio devices:', error);
    }
  };

  const loadVolume = async () => {
    try {
      const [virtualVol, outputVol] = await Promise.all([
        invoke<number>('get_virtual_volume'),
        invoke<number>('get_output_volume'),
      ]);
      setVirtualVolume(virtualVol);
      setOutputVolume(outputVol);
    } catch (error) {
      console.error('Failed to load volume:', error);
    }
  };

  const handlePlaySound = async (soundId: string, localOnly: boolean = false, concurrentAudio: boolean = true) => {
    try {
      console.log('Playing sound:', soundId, localOnly ? '(local only)' : '', concurrentAudio ? '(concurrent)' : '(single)');
      
      if (!concurrentAudio && (playingSounds.size || pausedSounds.size)) {
        console.log('Stopping all sounds before playing new one (concurrent audio disabled)');
        await invoke('stop_all_sounds');
        setPlayingSounds(() => {
          return new Set();
        });
        setPausedSounds(new Map());
        setLocalOnlySounds(new Set());
      }
      
      if (localOnly) {
        const result = await invoke('play_sound_local', { id: soundId });
        forgetPause(soundId);
        console.log('Local play result:', result);
        setPlayingSounds(prev => new Set(prev).add(soundId));
        setLocalOnlySounds(prev => new Set(prev).add(soundId));
      } else {
        const result = await invoke('play_sound', { id: soundId });
        forgetPause(soundId);
        console.log('Play result:', result);
        setPlayingSounds(prev => new Set(prev).add(soundId));
        setLocalOnlySounds(prev => {
          const newSet = new Set(prev);
          newSet.delete(soundId);
          return newSet;
        });
      }
    } catch (error) {
      console.error('Failed to play sound:', error);
    }
  };

  const handleStopSound = async (soundId: string) => {
    try {
      await invoke('stop_sound', { id: soundId });
      forgetPause(soundId);
      setPlayingSounds(prev => {
        const newSet = new Set(prev);
        newSet.delete(soundId);
        return newSet;
      });
      setLocalOnlySounds(prev => {
        const newSet = new Set(prev);
        newSet.delete(soundId);
        return newSet;
      });
    } catch (error) {
      console.error('Failed to stop sound:', error);
    }
  };

  const handleStopAllSounds = async () => {
    try {
      await invoke('stop_all_sounds');
      setPlayingSounds(new Set());
      setPausedSounds(new Map());
      setLocalOnlySounds(new Set());
    } catch (error) {
      console.error('Failed to stop all sounds:', error);
    }
  };

  const handleSeekSound = async (soundId: string, position: number) => {
    try {
      const isLocalOnly = localOnlySounds.has(soundId);
      await invoke('seek_sound', { id: soundId, position, localOnly: isLocalOnly });
      console.log('Seeked sound:', soundId, 'to position:', position, 'local_only:', isLocalOnly);
    } catch (error) {
      console.error('Failed to seek sound:', error);
    }
  };

  const getPlaybackPosition = async (soundId: string): Promise<number | null> => {
    try {
      const position = await invoke<number | null>('get_playback_position', { soundId });
      return position;
    } catch (error) {
      console.error('Failed to get playback position:', error);
      return null;
    }
  };

  const handleVirtualVolumeChange = async (newVolume: number) => {
    try {
      await invoke('set_virtual_volume', { volume: newVolume });
      setVirtualVolume(newVolume);
      
      await invoke('update_device_volumes_command');
    } catch (error) {
      console.error('Failed to set virtual volume:', error);
    }
  };

  const handleOutputVolumeChange = async (newVolume: number) => {
    try {
      console.log("set output vol");
      await invoke('set_output_volume', { volume: newVolume });
      setOutputVolume(newVolume);
      
      await invoke('update_device_volumes_command');
    } catch (error) {
      console.error('Failed to set output volume:', error);
    }
  };

  const handleOutputDeviceChange = async (deviceName: string) => {
    try {
      await invoke('set_output_device', { deviceName });
      setSelectedOutputDevice(deviceName);
    } catch (error) {
      console.error('Failed to set output device:', error);
    }
  };

  const handleInputDeviceChange = async (deviceName: string) => {
    try {
      await invoke('set_input_device', { deviceName });
      setSelectedInputDevice(deviceName);
    } catch (error) {
      console.error('Failed to set input device:', error);
    }
  };

  const loadMicStatus = async () => {
    try {
      setMicStatus(await invoke<MicStatus>('get_mic_status'));
    } catch (error) {
      console.error('Failed to get mic status:', error);
    }
  };

  const enableMic = async (deviceId: string) => {
    setMicBusy(true);
    setMicError(null);
    try {
      setMicStatus(await invoke<MicStatus>('enable_mic', { deviceId }));
    } catch (error) {
      setMicError(String(error));
    } finally {
      setMicBusy(false);
    }
  };

  const disableMic = async (deviceId: string) => {
    setMicBusy(true);
    setMicError(null);
    try {
      setMicStatus(await invoke<MicStatus>('disable_mic', { deviceId }));
    } catch (error) {
      setMicError(String(error));
    } finally {
      setMicBusy(false);
    }
  };

  const debugAudioStatus = async () => {
    try {
      const status = await invoke<string>('get_audio_status');
      console.log('Audio Status:', status);
    } catch (error) {
      console.error('Failed to get audio status:', error);
    }
  };


  useEffect(() => {
    if (playingSounds.size === 0) return;

    let cancelled = false;
    const interval = setInterval(async () => {
      try {

        const currentlyPlaying = await invoke<string[]>('get_playing_sounds');
        if (cancelled) return;
        

        setPlayingSounds(() => {
          const newSet = new Set(currentlyPlaying);
          return newSet;
        });
        
        setLocalOnlySounds(prev => {
          const newLocalOnlySet = new Set<string>();
          for (const soundId of [...currentlyPlaying, ...pausedSounds.keys()]) {
            if (prev.has(soundId)) {
              newLocalOnlySet.add(soundId);
            }
          }
          return newLocalOnlySet;
        });
      } catch (error) {
        console.error('Failed to check playing sounds:', error);
      }
    }, 500);

    return () => { cancelled = true; clearInterval(interval); };
  }, [playingSounds, pausedSounds]);

  useEffect(() => {
    loadAudioDevices();
    loadVolume();
    loadMicStatus();
  }, []);


  const debugPlaybackPosition = async (soundId: string) => {
    try {
      const pos = await getPlaybackPosition(soundId);
      console.log(`Playback position for ${soundId}:`, pos);
    } catch (error) {
      console.error('Failed to get playback position:', error);
    }
  };


  const getOutputDevices = () => {
    return audioDevices.filter(d => d.device_type === 'output');
  };


  return {
    audioDevices,
    getOutputDevices,
    selectedOutputDevice,
    selectedInputDevice,
    virtualVolume,
    outputVolume,
    playingSounds,
    pausedSounds,
    setSoundPaused,
    localOnlySounds,
    handlePlaySound,
    handleStopSound,
    handleStopAllSounds,
    handleSeekSound,
    getPlaybackPosition,
    handleVirtualVolumeChange,
    debugPlaybackPosition,
    handleOutputVolumeChange,
    handleOutputDeviceChange,
    handleInputDeviceChange,
    debugAudioStatus,
    micStatus,
    micBusy,
    micError,
    loadMicStatus,
    enableMic,
    disableMic,
  };
}; 