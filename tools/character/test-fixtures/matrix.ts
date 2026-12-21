export function matrixFixture() {
  return {
    actorId: 'fixture',
    name: 'test',
    identity: 'identity',
    primary: 'stand_blue',
    canvas: { width: 80, height: 120 },
    margin: 3,
    background: [233, 233, 233],
    outfits: [
      { id: 'blue', label: 'blue', brief: 'shirt' },
      { id: 'red', label: 'red', brief: 'coat' },
    ],
    poses: [
      { id: 'stand', label: 'standing', brief: 'neutral', coverage: { blue: 'required', red: 'optional' } },
      { id: 'wave', label: 'wave', brief: 'raised', coverage: { blue: 'required', red: 'forbidden' } },
    ],
    optional: [] as string[],
    expressions: ['smile'],
    accessories: [],
  }
}
