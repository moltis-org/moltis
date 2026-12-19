// @generated
// This file was automatically generated and should not be edited.

@_exported import ApolloAPI
@_spi(Execution) @_spi(Unsafe) import ApolloAPI

extension MoltisAPI {
  nonisolated struct SetVoicewakeMutation: GraphQLMutation {
    static let operationName: String = "SetVoicewake"
    static let operationDocument: ApolloAPI.OperationDocument = .init(
      definition: .init(
        #"mutation SetVoicewake($input: JSON!) { voicewake { __typename set(input: $input) { __typename ok } } }"#
      ))

    public var input: JSON

    public init(input: JSON) {
      self.input = input
    }

    @_spi(Unsafe) public var __variables: Variables? { ["input": input] }

    nonisolated struct Data: MoltisAPI.SelectionSet {
      let __data: DataDict
      init(_dataDict: DataDict) { __data = _dataDict }

      static var __parentType: any ApolloAPI.ParentType { MoltisAPI.Objects.MutationRoot }
      static var __selections: [ApolloAPI.Selection] { [
        .field("voicewake", Voicewake.self),
      ] }
      static var __fulfilledFragments: [any ApolloAPI.SelectionSet.Type] { [
        SetVoicewakeMutation.Data.self
      ] }

      var voicewake: Voicewake { __data["voicewake"] }

      /// Voicewake
      ///
      /// Parent Type: `VoicewakeMutation`
      nonisolated struct Voicewake: MoltisAPI.SelectionSet {
        let __data: DataDict
        init(_dataDict: DataDict) { __data = _dataDict }

        static var __parentType: any ApolloAPI.ParentType { MoltisAPI.Objects.VoicewakeMutation }
        static var __selections: [ApolloAPI.Selection] { [
          .field("__typename", String.self),
          .field("set", Set.self, arguments: ["input": .variable("input")]),
        ] }
        static var __fulfilledFragments: [any ApolloAPI.SelectionSet.Type] { [
          SetVoicewakeMutation.Data.Voicewake.self
        ] }

        var set: Set { __data["set"] }

        /// Voicewake.Set
        ///
        /// Parent Type: `BoolResult`
        nonisolated struct Set: MoltisAPI.SelectionSet {
          let __data: DataDict
          init(_dataDict: DataDict) { __data = _dataDict }

          static var __parentType: any ApolloAPI.ParentType { MoltisAPI.Objects.BoolResult }
          static var __selections: [ApolloAPI.Selection] { [
            .field("__typename", String.self),
            .field("ok", Bool.self),
          ] }
          static var __fulfilledFragments: [any ApolloAPI.SelectionSet.Type] { [
            SetVoicewakeMutation.Data.Voicewake.Set.self
          ] }

          var ok: Bool { __data["ok"] }
        }
      }
    }
  }

}