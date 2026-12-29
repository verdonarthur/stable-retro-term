//! A PTY that removes graphics commands from the child's output before the parser discards them.

use std::fs::File;
use std::io::{self, Read};
use std::sync::{Arc, Mutex};

use alacritty_terminal::event::{OnResize, WindowSize};
use alacritty_terminal::tty::{ChildEvent, EventedPty, EventedReadWrite, Pty};
use memchr::{memchr, memmem};
use polling::{Event, PollMode, Poller};

use crate::graphics::{self, Decoder, Images, MAX_COMMAND_BYTES};

const ESC: u8 = 0x1b;
const CAN: u8 = 0x18;
const SUB: u8 = 0x1a;
/// Command bytes to read before the event loop gets a turn. It must exceed the kernel's PTY
/// buffer, because the event loop reads only once after the child exits.
const MAX_COMMAND_READ: usize = 256 << 10;

pub(crate) struct GraphicsPty {
    pty: Pty,
    reader: Filter<File>,
}

impl GraphicsPty {
    pub(crate) fn new(pty: Pty, size: WindowSize, images: Arc<Mutex<Images>>) -> io::Result<Self> {
        let reader = Filter::new(pty.file().try_clone()?, size, images);
        Ok(Self { pty, reader })
    }
}

impl EventedReadWrite for GraphicsPty {
    type Reader = Filter<File>;
    type Writer = File;

    #[expect(unsafe_code, reason = "the trait declares this method unsafe")]
    unsafe fn register(
        &mut self,
        poll: &Arc<Poller>,
        interest: Event,
        mode: PollMode,
    ) -> io::Result<()> {
        // SAFETY: the caller keeps `self`, which owns the inner PTY, alive while registered.
        unsafe { self.pty.register(poll, interest, mode) }
    }

    fn reregister(
        &mut self,
        poll: &Arc<Poller>,
        interest: Event,
        mode: PollMode,
    ) -> io::Result<()> {
        self.pty.reregister(poll, interest, mode)
    }

    fn deregister(&mut self, poll: &Arc<Poller>) -> io::Result<()> {
        self.pty.deregister(poll)
    }

    fn reader(&mut self) -> &mut Self::Reader {
        &mut self.reader
    }

    fn writer(&mut self) -> &mut Self::Writer {
        self.pty.writer()
    }
}

impl EventedPty for GraphicsPty {
    fn next_child_event(&mut self) -> Option<ChildEvent> {
        self.pty.next_child_event()
    }
}

impl OnResize for GraphicsPty {
    fn on_resize(&mut self, size: WindowSize) {
        self.reader.size = size;
        self.pty.on_resize(size);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Text,
    /// After `ESC`, which is not in the output yet.
    Escape,
    /// After `ESC _`.
    CommandStart,
    Command,
    CommandEscape,
}

/// Empties graphics commands and adds the text that places the image. Other bytes stay the same.
/// The empty command still ends an unfinished escape sequence, as the full command would.
///
/// The event loop can hold the terminal lock during a read, so this must never take that lock.
pub(crate) struct Filter<R> {
    inner: R,
    size: WindowSize,
    images: Arc<Mutex<Images>>,
    decoder: Decoder,
    state: State,
    command: Vec<u8>,
    /// Output that did not fit in the caller's buffer, from `sent` on.
    pending: Vec<u8>,
    sent: usize,
    /// Filtered input bytes since the event loop last had a turn.
    filtered: usize,
}

impl<R> Filter<R> {
    fn new(inner: R, size: WindowSize, images: Arc<Mutex<Images>>) -> Self {
        Self {
            inner,
            size,
            images,
            decoder: Decoder::default(),
            state: State::Text,
            command: Vec::new(),
            pending: Vec::new(),
            sent: 0,
            filtered: 0,
        }
    }

    fn take_pending(&mut self, output: &mut [u8]) -> usize {
        let rest = &self.pending[self.sent..];
        let count = rest.len().min(output.len());
        output[..count].copy_from_slice(&rest[..count]);
        self.sent += count;
        if self.sent == self.pending.len() {
            self.pending.clear();
            self.sent = 0;
        }
        count
    }

    fn process(&mut self, mut input: &[u8]) {
        while let Some(&byte) = input.first() {
            match self.state {
                State::Text => {
                    let end = memchr(ESC, input).unwrap_or(input.len());
                    self.pending.extend_from_slice(&input[..end]);
                    input = &input[end..];
                    if !input.is_empty() {
                        self.state = State::Escape;
                        input = &input[1..];
                    }
                }
                State::Escape => {
                    if byte == b'_' {
                        self.pending.extend_from_slice(b"\x1b_");
                        self.state = State::CommandStart;
                        input = &input[1..];
                    } else {
                        self.pending.push(ESC);
                        self.state = State::Text;
                    }
                }
                State::CommandStart => {
                    if byte == b'G' {
                        self.state = State::Command;
                        input = &input[1..];
                    } else {
                        self.state = State::Text;
                    }
                }
                State::Command => {
                    let end = input
                        .iter()
                        .position(|byte| matches!(*byte, ESC | CAN | SUB))
                        .unwrap_or(input.len());
                    let room = (MAX_COMMAND_BYTES + 1).saturating_sub(self.command.len());
                    self.command.extend_from_slice(&input[..end.min(room)]);
                    input = &input[end..];
                    match input.first() {
                        Some(&ESC) => {
                            self.state = State::CommandEscape;
                            input = &input[1..];
                        }
                        Some(_) => self.cancel(State::Text),
                        None => {}
                    }
                }
                State::CommandEscape => {
                    if byte == b'\\' {
                        self.pending.extend_from_slice(b"\x1b\\");
                        self.finish_command();
                        input = &input[1..];
                    } else {
                        // Another escape sequence cancels the command.
                        self.cancel(State::Escape);
                    }
                }
            }
        }
    }

    fn cancel(&mut self, next: State) {
        self.command = Vec::new();
        self.decoder.abort();
        self.state = next;
    }

    fn finish_command(&mut self) {
        self.state = State::Text;
        if self.command.len() > MAX_COMMAND_BYTES {
            self.cancel(State::Text);
            return;
        }
        let image = self.decoder.command(&self.command, self.size);
        self.command.clear();
        if let Some(image) = image {
            self.command = Vec::new();
            let mut images = self.images.lock().expect("image lock");
            graphics::place(&mut images, image, self.size, &mut self.pending);
        }
    }
}

impl<R: Read> Read for Filter<R> {
    /// Returns zero only at the end of the input, because the event loop stops reading there.
    /// Blocks early after many command bytes. The poller then reports the rest of the input.
    fn read(&mut self, output: &mut [u8]) -> io::Result<usize> {
        if output.is_empty() {
            return Ok(0);
        }
        if !self.pending.is_empty() {
            return Ok(self.take_pending(output));
        }
        loop {
            if self.filtered >= MAX_COMMAND_READ {
                self.filtered = 0;
                return Err(io::ErrorKind::WouldBlock.into());
            }
            let count = self.inner.read(output).inspect_err(|_| self.filtered = 0)?;
            if count == 0 {
                if self.state == State::Escape {
                    self.state = State::Text;
                    output[0] = ESC;
                    return Ok(1);
                }
                return Ok(0);
            }
            let mut plain = 0;
            if self.state == State::Text {
                plain = memmem::find(&output[..count], b"\x1b_").unwrap_or_else(|| {
                    if output[count - 1] == ESC {
                        count - 1
                    } else {
                        count
                    }
                });
            }
            if plain < count {
                let input = output[plain..count].to_vec();
                self.filtered += input.len();
                self.process(&input);
            }
            let total = plain + self.take_pending(&mut output[plain..]);
            if total > 0 {
                return Ok(total);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;

    use super::*;
    use crate::graphics::tests::SIZE;

    /// A 2x2 cell image. The pixels are 9x17 zeros in raw base64.
    fn command() -> Vec<u8> {
        let data = "A".repeat(9 * 17 * 4 / 3 * 4);
        format!("\x1b_Ga=T,f=32,s=9,v=17;{data}\x1b\\").into_bytes()
    }

    /// The output for `command` as image number `id` of the session.
    fn placed(id: char) -> String {
        let zero = '\u{E0100}';
        let marker = format!("{}{zero}{zero}{zero}{id}{zero}", '\u{10EEEE}');
        let next = '\u{E0101}';
        format!("\x1b_\x1b\\{marker}{zero}\x08\x1bD{marker}{next}\x08\x1b[2C")
    }

    /// Each entry is the result of one read. `None` would block.
    struct Script(VecDeque<Option<Vec<u8>>>);

    impl Read for Script {
        fn read(&mut self, output: &mut [u8]) -> io::Result<usize> {
            let Some(entry) = self.0.pop_front() else {
                return Ok(0);
            };
            let mut data = entry.ok_or(io::ErrorKind::WouldBlock)?;
            let count = data.len().min(output.len());
            output[..count].copy_from_slice(&data[..count]);
            if count < data.len() {
                self.0.push_front(Some(data.split_off(count)));
            }
            Ok(count)
        }
    }

    fn filter(reads: impl IntoIterator<Item = Option<Vec<u8>>>) -> Filter<Script> {
        let script = Script(reads.into_iter().collect());
        Filter::new(script, SIZE, Arc::default())
    }

    fn read_all(mut filter: Filter<Script>, buffer: usize) -> Vec<u8> {
        let mut buffer = vec![0; buffer];
        let mut output = Vec::new();
        loop {
            match filter.read(&mut buffer) {
                Ok(0) => return output,
                Ok(count) => output.extend_from_slice(&buffer[..count]),
                Err(error) => assert_eq!(error.kind(), io::ErrorKind::WouldBlock),
            }
        }
    }

    #[test]
    fn a_command_can_split_at_every_byte() {
        let input = [b"before\x1b[1m".as_slice(), &command(), b"after"].concat();
        let expected = format!("before\x1b[1m{}after", placed('\u{E0100}')).into_bytes();
        for at in 0..=input.len() {
            let (first, second) = input.split_at(at);
            let reads = [first, second].map(|part| (!part.is_empty()).then(|| part.to_vec()));
            assert_eq!(read_all(filter(reads), 4096), expected, "split at {at}");
        }
    }

    #[test]
    fn small_buffers_keep_all_output() {
        let input = [command(), b"text".to_vec(), command()].concat();
        for buffer in [1, 2, 3, 7, 64] {
            let output = read_all(filter([Some(input.clone())]), buffer);
            let expected = placed('\u{E0100}') + "text" + &placed('\u{E0101}');
            assert_eq!(String::from_utf8(output).unwrap(), expected, "{buffer}");
        }
    }

    #[test]
    fn other_sequences_pass_through() {
        for input in [
            "plain \x1b[31mred\x1b[0m é界",
            "\x1b_other command\x1b\\text",
            "\x1b_\x1b\\text",
            "\x1b]0;title\x1b\\\x1bPdevice\x1b\\",
            "\x1b\x1b\x1b[A",
            "trailing\x1b",
        ] {
            for split in 0..=input.len() {
                let (first, second) = input.as_bytes().split_at(split);
                let reads = [first, second]
                    .into_iter()
                    .filter(|part| !part.is_empty())
                    .map(|part| Some(part.to_vec()));
                assert_eq!(read_all(filter(reads), 4096), input.as_bytes(), "{input:?}");
            }
        }
    }

    #[test]
    fn unsupported_and_cancelled_commands_leave_no_text() {
        let input = b"a\x1b_Ga=q,i=1;AAAA\x1b\\b\x1b_Ga=T,f=32\x1b[1mc\x1b_Ga=T\x18d".to_vec();
        assert_eq!(
            read_all(filter([Some(input)]), 4096),
            b"a\x1b_\x1b\\b\x1b_\x1b[1mc\x1b_\x18d"
        );
    }

    #[test]
    fn a_command_ends_an_unfinished_sequence() {
        let input = b"\x1b[\x1b_Ga=d\x1b\\2J".to_vec();
        assert_eq!(read_all(filter([Some(input)]), 4096), b"\x1b[\x1b_\x1b\\2J");
    }

    #[test]
    fn a_command_body_reads_on_until_the_input_blocks() {
        let mut filter = filter([
            Some(b"\x1b_G".to_vec()),
            Some(b"a=d".to_vec()),
            Some(b"\x1b\\text".to_vec()),
            Some(b"\x1b".to_vec()),
            None,
        ]);
        let mut buffer = [0; 64];
        assert_eq!(filter.read(&mut buffer).unwrap(), 2);
        assert_eq!(filter.read(&mut buffer).unwrap(), 6);
        let error = filter.read(&mut buffer).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::WouldBlock);
    }

    #[test]
    fn an_endless_command_gives_the_event_loop_a_turn() {
        let input = b"\x1b_G".as_slice().chain(io::repeat(b'A'));
        let mut filter = Filter::new(input, SIZE, Arc::default());
        let mut buffer = [0; 4096];
        assert_eq!(filter.read(&mut buffer).unwrap(), 2);
        for _ in 0..2 * MAX_COMMAND_BYTES / MAX_COMMAND_READ {
            let error = filter.read(&mut buffer).unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::WouldBlock);
        }
        assert!(filter.command.len() <= MAX_COMMAND_BYTES + 1);
    }
}
