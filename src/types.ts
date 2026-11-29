// Shared data contract. Mirrors crates/recap-core/src/lib.rs. Change both together, and SPEC.md.
export interface Word { text: string; start: number; end: number }
export interface Segment { id: string; speaker: string; start: number; end: number; text: string; words?: Word[]; language?: string }
export interface Transcript { language: string; durationSec: number; segments: Segment[]; speakers: Record<string, string> }
export interface ActionItem { id: string; text: string; owner?: string; due?: string; done: boolean }
export interface Notes {
  title: string; date: string; participants: string[];
  summary: string; keyPoints: string[]; decisions: string[];
  actionItems: ActionItem[]; openQuestions: string[];
  language: string; model: string;
}
export interface ChatMessage { role: 'user' | 'assistant'; content: string; at: string }
export type MeetingStatus = 'recording' | 'transcribing' | 'diarizing' | 'writing-notes' | 'ready' | 'error';
export interface Meeting {
  id: string; createdAt: string;
  source: { kind: 'file' | 'live'; path?: string };
  audioPath: string; transcript?: Transcript; notes?: Notes; chat: ChatMessage[];
  status: MeetingStatus; error?: string;
}
